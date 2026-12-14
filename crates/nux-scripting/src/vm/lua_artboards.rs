// Translated from:
// /Users/levi/dev/oss/rive-runtime/src/lua/lua_artboards.cpp
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result, with_lent_lua_result, with_lent_vm_result};
use nux_runtime::{ScriptAnimation, ScriptAnimationTime, ScriptArtboard, ScriptMethod, ScriptNode};

use nux_runtime::source::math::raw_path::RawPath;

use super::lua_input::ScriptedScrollEvent;
use super::lua_mat2d::{ScriptedMat2D, ensure_mat2d_tag, push_mat2d};
use super::lua_paint::create_scripted_paint_data_vm;
use super::lua_path::{ScriptedPath, create_scripted_path_vm};
use super::lua_renderer::ScriptedRenderer;
use super::lua_renderer_library::RendererBindings;
use super::userdata_tags::{
    self, HostFn, borrow_tagged, borrow_tagged_mut, check_tagged_userdata,
    create_tagged_userdata_vm, get_arg, get_string_arg, install_methods_and_meta_tag,
    push_cached_method, push_tagged_userdata,
};
use super::view_model::create_scripted_view_model;

const ANIMATION_METHODS_KEY: &str = "nuxie.animation.methods";
const ARTBOARD_METHODS_KEY: &str = "nuxie.artboard.methods";
const NODE_METHODS_KEY: &str = "nuxie.node.methods";

struct ArtboardTagsInstalled;

fn ensure_artboard_tags(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<ArtboardTagsInstalled>().is_some() {
        return Ok(());
    }
    ensure_mat2d_tag(vm)?;

    install_methods_and_meta_tag(
        vm,
        userdata_tags::ANIMATION,
        ANIMATION_METHODS_KEY,
        &[
            ("advance", animation_advance as HostFn),
            ("setTime", animation_set_time),
            ("setTimeFrames", animation_set_time_frames),
            ("setTimePercentage", animation_set_time_percentage),
        ],
        &[
            ("__index", animation_index as HostFn),
            ("__namecall", animation_namecall),
        ],
    )?;
    vm.register_direct_fields::<ScriptedAnimation>(
        userdata_tags::ANIMATION,
        &[("duration", |a| f64::from(a.animation.duration()))],
    )?;

    install_methods_and_meta_tag(
        vm,
        userdata_tags::ARTBOARD,
        ARTBOARD_METHODS_KEY,
        &[
            ("bounds", artboard_bounds as HostFn),
            ("addToPath", artboard_add_to_path),
            ("pointerDown", artboard_pointer_down),
            ("pointerMove", artboard_pointer_move),
            ("pointerUp", artboard_pointer_up),
            ("pointerExit", artboard_pointer_exit),
            ("gamepadConnected", artboard_gamepad_connected),
            ("gamepadEvent", artboard_gamepad_event),
            ("gamepadDisconnected", artboard_gamepad_disconnected),
            ("pointerScroll", artboard_pointer_scroll),
            ("instance", artboard_instance),
            ("advance", artboard_advance),
            ("animation", artboard_animation),
            ("node", artboard_node),
            ("propertyKey", artboard_property_key),
            ("drawModulated", artboard_draw_modulated),
            ("draw", artboard_draw),
        ],
        &[
            ("__index", artboard_index as HostFn),
            ("__newindex", artboard_newindex),
            ("__namecall", artboard_namecall),
        ],
    )?;

    install_methods_and_meta_tag(
        vm,
        userdata_tags::NODE,
        NODE_METHODS_KEY,
        &[
            ("decompose", node_decompose as HostFn),
            ("asPath", node_as_path),
            ("asPaint", node_as_paint),
        ],
        &[
            ("__index", node_index as HostFn),
            ("__newindex", node_newindex),
            ("__namecall", node_namecall),
        ],
    )?;
    vm.register_direct_fields::<ScriptedNode>(
        userdata_tags::NODE,
        &[
            ("x", |n| f64::from(n.node.x())),
            ("y", |n| f64::from(n.node.y())),
            ("rotation", |n| f64::from(n.node.rotation())),
            ("scaleX", |n| f64::from(n.node.scale_x())),
            ("scaleY", |n| f64::from(n.node.scale_y())),
        ],
    )?;

    vm.set_app_data(ArtboardTagsInstalled);
    Ok(())
}

impl RendererBindings {
    pub(crate) fn create_scripted_artboard(
        &self,
        lua: &Lua,
        artboard: Box<dyn ScriptArtboard>,
    ) -> Result<AnyUserData> {
        lua.with_vm(|vm| ensure_artboard_tags(vm).map_err(Error::from))?;
        lua.create_tagged_userdata(
            ScriptedArtboard::new(artboard, self.clone()),
            userdata_tags::ARTBOARD,
        )
    }
}

pub(super) fn create_scripted_node_userdata(lua: &Lua, node: ScriptedNode) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_artboard_tags(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(node, userdata_tags::NODE)
}

struct ScriptedArtboardOwner {
    artboard: Box<dyn ScriptArtboard>,
    /// Held by an artboard `artboard:instance()` made, for as long as
    /// anything keeps the instance.
    _slot: Option<ArtboardInstanceSlot>,
}

/// The most artboard instances a script VM may hold at once
/// (`artboard:instance()`). Each builds a full copy of the artboard's object
/// graph, whose size the runtime does not report, so this is a count beside
/// the host memory budget rather than a charge in bytes.
const MAX_ARTBOARD_INSTANCES: usize = 1024;

/// The VM's count of live artboard instances.
#[derive(Clone, Default)]
struct LiveArtboardInstances(Rc<Cell<usize>>);

/// One live artboard instance, counted until it drops.
struct ArtboardInstanceSlot(Rc<Cell<usize>>);

impl ArtboardInstanceSlot {
    fn admit_vm(vm: &mut vm::Vm) -> std::result::Result<Self, HostError> {
        let live = match vm.app_data::<LiveArtboardInstances>() {
            Some(live) => (*live).clone(),
            None => {
                let live = LiveArtboardInstances::default();
                vm.set_app_data(live.clone());
                live
            }
        };
        let count = live.0.get();
        if count >= MAX_ARTBOARD_INSTANCES {
            return Err(Error::runtime(format!(
                "script VM may hold at most {MAX_ARTBOARD_INSTANCES} artboard instances"
            ))
            .into_host());
        }
        live.0.set(count.saturating_add(1));
        Ok(Self(live.0))
    }
}

impl Drop for ArtboardInstanceSlot {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
    }
}

struct ScriptedArtboard {
    owner: Rc<ScriptedArtboardOwner>,
    bindings: RendererBindings,
    data: RefCell<Option<vm::Value>>,
}

struct ScriptedAnimation {
    owner: Rc<ScriptedArtboardOwner>,
    animation: ScriptAnimation,
}

impl ScriptedArtboard {
    fn new(artboard: Box<dyn ScriptArtboard>, bindings: RendererBindings) -> Self {
        Self::owned(
            ScriptedArtboardOwner {
                artboard,
                _slot: None,
            },
            bindings,
        )
    }

    fn owned(owner: ScriptedArtboardOwner, bindings: RendererBindings) -> Self {
        Self {
            owner: Rc::new(owner),
            bindings,
            data: RefCell::new(None),
        }
    }
}

// ---- ScriptedAnimation -----------------------------------------------------

fn check_animation(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedAnimation>>, HostError> {
    check_tagged_userdata::<ScriptedAnimation>(ctx, 1, userdata_tags::ANIMATION, "Animation")
}

fn animation_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_animation(ctx)?;
    let key = ctx.value(2)?;
    let Some(bytes) = userdata_tags::short_key_bytes(ctx, &key, b"duration".len())? else {
        return push_cached_method(ctx, ANIMATION_METHODS_KEY, key);
    };
    match bytes.as_slice() {
        b"duration" => {
            let duration = borrow_tagged(&cell, "Animation")?.animation.duration();
            ctx.push(f64::from(duration))?;
            Ok(1)
        }
        _ => push_cached_method(ctx, ANIMATION_METHODS_KEY, key),
    }
}

fn animation_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"advance" => animation_advance(ctx),
        b"setTime" => animation_set_time(ctx),
        b"setTimeFrames" => animation_set_time_frames(ctx),
        b"setTimePercentage" => animation_set_time_percentage(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of Animation",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn animation_advance(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_animation(ctx)?;
    let seconds = get_arg::<f32>(ctx, 2)?;
    let (owner, mut animation) = {
        let this = borrow_tagged(&cell, "Animation")?;
        (Rc::clone(&this.owner), this.animation.clone())
    };
    let advanced = with_lent_vm_result(ctx, || {
        owner
            .artboard
            .retained_handle()
            .advance_animation(&mut animation, seconds)
            .map_err(|error| Error::runtime(error.to_string()).into_host())
    })?;
    ctx.push(advanced)?;
    Ok(1)
}

fn animation_set_time_mode(
    ctx: &mut HostCtx<'_>,
    mode: ScriptAnimationTime,
) -> std::result::Result<usize, HostError> {
    let cell = check_animation(ctx)?;
    let value = get_arg::<f32>(ctx, 2)?;
    let (owner, mut animation) = {
        let this = borrow_tagged(&cell, "Animation")?;
        (Rc::clone(&this.owner), this.animation.clone())
    };
    with_lent_vm_result(ctx, || {
        owner
            .artboard
            .retained_handle()
            .set_animation_time(&mut animation, value, mode)
            .map_err(|error| Error::runtime(error.to_string()).into_host())
    })?;
    Ok(0)
}

fn animation_set_time(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    animation_set_time_mode(ctx, ScriptAnimationTime::Seconds)
}

fn animation_set_time_frames(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    animation_set_time_mode(ctx, ScriptAnimationTime::Frames)
}

fn animation_set_time_percentage(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    animation_set_time_mode(ctx, ScriptAnimationTime::Percentage)
}

// ---- ScriptedArtboard ------------------------------------------------------

fn check_artboard(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedArtboard>>, HostError> {
    check_tagged_userdata::<ScriptedArtboard>(ctx, 1, userdata_tags::ARTBOARD, "Artboard")
}

fn artboard_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let key = ctx.value(2)?;
    let Some(bytes) = userdata_tags::short_key_bytes(ctx, &key, b"frameOrigin".len())? else {
        return push_cached_method(ctx, ARTBOARD_METHODS_KEY, key);
    };
    match bytes.as_slice() {
        b"width" => {
            let this = borrow_tagged(&cell, "Artboard")?;
            let owner = Rc::clone(&this.owner);
            let width = with_lent_vm_result(ctx, || Ok(owner.artboard.width()))?;
            drop(this);
            ctx.push(f64::from(width))?;
            Ok(1)
        }
        b"height" => {
            let this = borrow_tagged(&cell, "Artboard")?;
            let owner = Rc::clone(&this.owner);
            let height = with_lent_vm_result(ctx, || Ok(owner.artboard.height()))?;
            drop(this);
            ctx.push(f64::from(height))?;
            Ok(1)
        }
        b"frameOrigin" => {
            let this = borrow_tagged(&cell, "Artboard")?;
            let owner = Rc::clone(&this.owner);
            let origin = with_lent_vm_result(ctx, || Ok(owner.artboard.frame_origin()))?;
            drop(this);
            ctx.push(origin)?;
            Ok(1)
        }
        b"data" => {
            let this = borrow_tagged(&cell, "Artboard")?;
            let cached = {
                let slot = crate::SafeRefCell::safe_borrow(&this.data).map_err(Error::into_host)?;
                slot.clone()
            };
            if let Some(cloned) = cached {
                drop(this);
                ctx.push(cloned)?;
                return Ok(1);
            }
            let owner = Rc::clone(&this.owner);
            let model = with_lent_vm_result(ctx, || Ok(owner.artboard.data()))?;
            let data = match model {
                Some(model) => with_lent_lua_result(ctx, |lua| {
                    Ok(vm::Value::Table(
                        create_scripted_view_model(lua, model)?.raw()?.clone(),
                    ))
                })?,
                None => vm::Value::Nil,
            };
            *crate::SafeRefCell::safe_borrow_mut(&this.data).map_err(Error::into_host)? =
                Some(data.clone());
            drop(this);
            ctx.push(data)?;
            Ok(1)
        }
        _ => push_cached_method(ctx, ARTBOARD_METHODS_KEY, key),
    }
}

fn artboard_newindex(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let key = ctx.value(2)?;
    let vm::Value::String(s) = key else {
        return Err(HostError::new(
            "attempt to assign to invalid field of Artboard",
        ));
    };
    let bytes = s.as_bytes(ctx)?;
    match bytes.as_slice() {
        b"width" => {
            let value = get_arg::<f32>(ctx, 3)?;
            let this = borrow_tagged_mut(&cell, "Artboard")?;
            let owner = Rc::clone(&this.owner);
            with_lent_vm_result(ctx, || {
                owner.artboard.retained_handle().set_width(value);
                Ok(())
            })?;
            Ok(0)
        }
        b"height" => {
            let value = get_arg::<f32>(ctx, 3)?;
            let this = borrow_tagged_mut(&cell, "Artboard")?;
            let owner = Rc::clone(&this.owner);
            with_lent_vm_result(ctx, || {
                owner.artboard.retained_handle().set_height(value);
                Ok(())
            })?;
            Ok(0)
        }
        b"frameOrigin" => {
            let value = get_arg::<bool>(ctx, 3)?;
            let this = borrow_tagged_mut(&cell, "Artboard")?;
            let owner = Rc::clone(&this.owner);
            with_lent_vm_result(ctx, || {
                owner.artboard.retained_handle().set_frame_origin(value);
                Ok(())
            })?;
            Ok(0)
        }
        _ => Err(HostError::new(format!(
            "cannot assign to field '{}' of Artboard",
            String::from_utf8_lossy(&bytes)
        ))),
    }
}

fn artboard_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"bounds" => artboard_bounds(ctx),
        b"addToPath" => artboard_add_to_path(ctx),
        b"pointerDown" => artboard_pointer_down(ctx),
        b"pointerMove" => artboard_pointer_move(ctx),
        b"pointerUp" => artboard_pointer_up(ctx),
        b"pointerExit" => artboard_pointer_exit(ctx),
        b"gamepadConnected" => artboard_gamepad_connected(ctx),
        b"gamepadEvent" => artboard_gamepad_event(ctx),
        b"gamepadDisconnected" => artboard_gamepad_disconnected(ctx),
        b"pointerScroll" => artboard_pointer_scroll(ctx),
        b"instance" => artboard_instance(ctx),
        b"advance" => artboard_advance(ctx),
        b"animation" => artboard_animation(ctx),
        b"node" => artboard_node(ctx),
        b"propertyKey" => artboard_property_key(ctx),
        b"drawModulated" => artboard_draw_modulated(ctx),
        b"draw" => artboard_draw(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of Artboard",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn artboard_bounds(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let this = borrow_tagged(&cell, "Artboard")?;
    let owner = Rc::clone(&this.owner);
    let bounds = with_lent_vm_result(ctx, || Ok(owner.artboard.bounds()))?;
    drop(this);
    ctx.push([bounds.min_x, bounds.min_y, 0.0_f32])?;
    ctx.push([bounds.max_x, bounds.max_y, 0.0_f32])?;
    Ok(2)
}

fn artboard_add_to_path(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let path_cell = check_tagged_userdata::<ScriptedPath>(ctx, 2, userdata_tags::PATH, "Path")?;
    let transform = match ctx.value(3)? {
        vm::Value::Nil => None,
        vm::Value::UserData(ud) => {
            let mat_cell = ud.cell::<ScriptedMat2D>(ctx)?;
            Some(borrow_tagged(&mat_cell, "Mat2D")?.0)
        }
        _ => return Err(ctx.type_error(3, "Mat2D")),
    };
    let this = borrow_tagged(&cell, "Artboard")?;
    let owner = Rc::clone(&this.owner);
    // Hold the destination Path's exclusive borrow across the host call so a
    // re-entrant `ScriptArtboard::add_to_path` callback cannot reset or mutate
    // the path before the measured geometry is appended.
    let mut path = borrow_tagged_mut(&path_cell, "Path")?;
    // What the artboard adds, measured on an empty path: the grown path must
    // fit the budget before it grows.
    let mut added = nux_render_api::RawPath::default();
    with_lent_vm_result(ctx, || {
        owner
            .artboard
            .retained_handle()
            .add_to_path(&mut added, transform)
            .map_err(|error| Error::runtime(error.to_string()).into_host())
    })?;
    // Charged and reserved before the path grows, as every path command is
    // (one more move, which a command after a closed contour injects); the
    // measured commands are then appended as commands, without rebuilding
    // the path.
    path.reserve_vm(
        ctx,
        added.verbs().len().saturating_add(1),
        added.points().len().saturating_add(1),
    )
    .map_err(Error::into_host)?;
    append_commands(&mut path.raw_path, &added);
    path.mark_dirty();
    Ok(0)
}

fn artboard_dispatch_input(
    ctx: &mut HostCtx<'_>,
    method: ScriptMethod,
) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let event = match ctx.value(2)? {
        vm::Value::UserData(ud) => ud,
        _ => return Err(ctx.type_error(2, "userdata")),
    };
    let invocation = super::listener_invocation::artboard_input_invocation_vm(method, &event)
        .map_err(Error::into_host)?;
    let this = borrow_tagged(&cell, "Artboard")?;
    let owner = Rc::clone(&this.owner);
    let result = with_lent_vm_result(ctx, || {
        owner
            .artboard
            .retained_handle()
            .dispatch_input(method, &invocation)
            .map_err(|error| Error::runtime(error.to_string()).into_host())
    })?;
    drop(this);
    ctx.push(f64::from(result))?;
    Ok(1)
}

fn artboard_pointer_down(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    artboard_dispatch_input(ctx, ScriptMethod::PointerDown)
}

fn artboard_pointer_move(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    artboard_dispatch_input(ctx, ScriptMethod::PointerMove)
}

fn artboard_pointer_up(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    artboard_dispatch_input(ctx, ScriptMethod::PointerUp)
}

fn artboard_pointer_exit(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    artboard_dispatch_input(ctx, ScriptMethod::PointerExit)
}

fn artboard_gamepad_connected(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    artboard_dispatch_input(ctx, ScriptMethod::GamepadConnected)
}

fn artboard_gamepad_event(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    artboard_dispatch_input(ctx, ScriptMethod::GamepadEvent)
}

fn artboard_gamepad_disconnected(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    artboard_dispatch_input(ctx, ScriptMethod::GamepadDisconnected)
}

fn artboard_pointer_scroll(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let event_cell = check_tagged_userdata::<ScriptedScrollEvent>(
        ctx,
        2,
        userdata_tags::SCROLL_EVENT,
        "ScrollEvent",
    )?;
    let (id, x, y, scroll_event, timestamp) = {
        let event = borrow_tagged(&event_cell, "ScrollEvent")?;
        (
            event.id,
            event.position.x,
            event.position.y,
            event.event,
            event.timestamp,
        )
    };
    let this = borrow_tagged(&cell, "Artboard")?;
    let owner = Rc::clone(&this.owner);
    let result = with_lent_vm_result(ctx, || {
        owner
            .artboard
            .retained_handle()
            .dispatch_scroll(id, x, y, scroll_event, timestamp)
            .map_err(|error| Error::runtime(error.to_string()).into_host())
    })?;
    drop(this);
    ctx.push(f64::from(result))?;
    Ok(1)
}

fn artboard_instance(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let view_model = match ctx.value(2)? {
        vm::Value::Nil => None,
        vm::Value::Table(table) => Some(table),
        _ => return Err(ctx.type_error(2, "table")),
    };
    let view_model = if view_model.is_some() {
        return Err(Error::runtime("ViewModel scripting is retired in nux-engine").into_host());
    } else {
        None
    };
    let slot = ArtboardInstanceSlot::admit_vm(ctx)?;
    let this = borrow_tagged(&cell, "Artboard")?;
    let (owner, bindings) = (Rc::clone(&this.owner), this.bindings.clone());
    let instance = with_lent_vm_result(ctx, || {
        bindings
            .with_factory(|factory| {
                owner
                    .artboard
                    .instance_with_factory(view_model, factory)
                    .map_err(|error| Error::runtime(error.to_string()))
            })
            .map_err(Error::into_host)
    })?;
    drop(this);
    let scripted = ScriptedArtboard::owned(
        ScriptedArtboardOwner {
            artboard: instance,
            _slot: Some(slot),
        },
        bindings,
    );
    push_tagged_userdata(ctx, scripted, userdata_tags::ARTBOARD)
}

fn artboard_advance(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let seconds = get_arg::<f32>(ctx, 2)?;
    let this = borrow_tagged(&cell, "Artboard")?;
    let owner = Rc::clone(&this.owner);
    let advanced = with_lent_vm_result(ctx, || {
        owner
            .artboard
            .retained_handle()
            .advance(seconds)
            .map_err(|error| Error::runtime(error.to_string()).into_host())
    })?;
    drop(this);
    ctx.push(advanced)?;
    Ok(1)
}

fn artboard_animation(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let name = get_string_arg(ctx, 2)?;
    let this = borrow_tagged(&cell, "Artboard")?;
    let owner = Rc::clone(&this.owner);
    let animation = with_lent_vm_result(ctx, || {
        owner
            .artboard
            .animation(&name)
            .map_err(|error| Error::runtime(error.to_string()).into_host())
    })?;
    drop(this);
    match animation {
        Some(animation) => push_tagged_userdata(
            ctx,
            ScriptedAnimation { owner, animation },
            userdata_tags::ANIMATION,
        ),
        None => {
            ctx.push(vm::Value::Nil)?;
            Ok(1)
        }
    }
}

fn artboard_node(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let name = get_string_arg(ctx, 2)?;
    let this = borrow_tagged(&cell, "Artboard")?;
    let owner = Rc::clone(&this.owner);
    let node = with_lent_vm_result(ctx, || {
        owner
            .artboard
            .node(&name)
            .map_err(|error| Error::runtime(error.to_string()).into_host())
    })?;
    drop(this);
    match node {
        Some(node) => push_tagged_userdata(
            ctx,
            ScriptedNode {
                node,
                owner: Some(owner),
            },
            userdata_tags::NODE,
        ),
        None => {
            ctx.push(vm::Value::Nil)?;
            Ok(1)
        }
    }
}

fn artboard_property_key(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let bytes = get_arg::<Vec<u8>>(ctx, 2)?;
    let this = borrow_tagged(&cell, "Artboard")?;
    let owner = Rc::clone(&this.owner);
    let key = with_lent_vm_result(ctx, || Ok(owner.artboard.property_key(&bytes)))?;
    drop(this);
    ctx.push(f64::from(key))?;
    Ok(1)
}

fn artboard_draw_modulated(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let renderer_cell =
        check_tagged_userdata::<ScriptedRenderer>(ctx, 2, userdata_tags::RENDERER, "Renderer")?;
    let key = get_arg::<u32>(ctx, 3)?;
    let this = borrow_tagged(&cell, "Artboard")?;
    let owner = Rc::clone(&this.owner);
    let (vm, loan) = ctx.vm_and_loan();
    with_lent_vm_result(vm, || {
        let scripted_renderer = borrow_tagged(&renderer_cell, "Renderer")?;
        scripted_renderer
            .bindings
            .with_factory(|factory| {
                scripted_renderer.with_renderer_mut(loan, |renderer| {
                    owner
                        .artboard
                        .retained_handle()
                        .draw_modulated(factory, renderer, key)
                        .map_err(|error| Error::runtime(error.to_string()))
                })
            })
            .map_err(Error::into_host)
    })?;
    Ok(0)
}

fn artboard_draw(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_artboard(ctx)?;
    let renderer_cell =
        check_tagged_userdata::<ScriptedRenderer>(ctx, 2, userdata_tags::RENDERER, "Renderer")?;
    match ctx.value(3)? {
        vm::Value::Nil => {}
        vm::Value::Function(_) => {
            return Err(Error::runtime("artboard draw visitor is not supported").into_host());
        }
        _ => return Err(ctx.type_error(3, "function")),
    }
    let this = borrow_tagged(&cell, "Artboard")?;
    let owner = Rc::clone(&this.owner);
    let (vm, loan) = ctx.vm_and_loan();
    with_lent_vm_result(vm, || {
        let scripted_renderer = borrow_tagged(&renderer_cell, "Renderer")?;
        scripted_renderer
            .bindings
            .with_factory(|factory| {
                scripted_renderer.with_renderer_mut(loan, |renderer| {
                    owner
                        .artboard
                        .retained_handle()
                        .draw(factory, renderer)
                        .map_err(|error| Error::runtime(error.to_string()))
                })
            })
            .map_err(Error::into_host)
    })?;
    Ok(0)
}

// ---- ScriptedNode ----------------------------------------------------------

pub(super) struct ScriptedNode {
    node: ScriptNode,
    owner: Option<Rc<ScriptedArtboardOwner>>,
}

impl ScriptedNode {
    pub(super) fn new(node: ScriptNode) -> Self {
        Self { node, owner: None }
    }
}

fn check_node(ctx: &mut HostCtx<'_>) -> std::result::Result<Rc<RefCell<ScriptedNode>>, HostError> {
    check_tagged_userdata::<ScriptedNode>(ctx, 1, userdata_tags::NODE, "Node")
}

fn node_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_node(ctx)?;
    let key = ctx.value(2)?;
    let Some(bytes) = userdata_tags::short_key_bytes(ctx, &key, b"worldTransform".len())? else {
        return push_cached_method(ctx, NODE_METHODS_KEY, key);
    };
    match bytes.as_slice() {
        b"x" => {
            let value = borrow_tagged(&cell, "Node")?.node.x();
            ctx.push(f64::from(value))?;
            Ok(1)
        }
        b"y" => {
            let value = borrow_tagged(&cell, "Node")?.node.y();
            ctx.push(f64::from(value))?;
            Ok(1)
        }
        b"position" => {
            let this = borrow_tagged(&cell, "Node")?;
            let vec = [this.node.x(), this.node.y(), 0.0_f32];
            drop(this);
            ctx.push(vec)?;
            Ok(1)
        }
        b"rotation" => {
            let value = borrow_tagged(&cell, "Node")?.node.rotation();
            ctx.push(f64::from(value))?;
            Ok(1)
        }
        b"scale" => {
            let this = borrow_tagged(&cell, "Node")?;
            let vec = [this.node.scale_x(), this.node.scale_y(), 0.0_f32];
            drop(this);
            ctx.push(vec)?;
            Ok(1)
        }
        b"scaleX" => {
            let value = borrow_tagged(&cell, "Node")?.node.scale_x();
            ctx.push(f64::from(value))?;
            Ok(1)
        }
        b"scaleY" => {
            let value = borrow_tagged(&cell, "Node")?.node.scale_y();
            ctx.push(f64::from(value))?;
            Ok(1)
        }
        b"worldTransform" => {
            let transform = borrow_tagged(&cell, "Node")?.node.world_transform();
            push_mat2d(ctx, transform)?;
            Ok(1)
        }
        b"children" => {
            let (children, owner) = {
                let this = borrow_tagged(&cell, "Node")?;
                (this.node.children(), this.owner.clone())
            };
            let table = ctx.create_table()?;
            for (index, child) in (1_i64..).zip(children) {
                let ud = create_tagged_userdata_vm(
                    ctx,
                    ScriptedNode {
                        node: child,
                        owner: owner.clone(),
                    },
                    userdata_tags::NODE,
                )?;
                table.raw_set(ctx, index, ud)?;
            }
            ctx.push(table)?;
            Ok(1)
        }
        b"parent" => {
            let (parent, owner) = {
                let this = borrow_tagged(&cell, "Node")?;
                (this.node.parent(), this.owner.clone())
            };
            match parent {
                Some(parent) => push_tagged_userdata(
                    ctx,
                    ScriptedNode {
                        node: parent,
                        owner,
                    },
                    userdata_tags::NODE,
                ),
                None => {
                    ctx.push(vm::Value::Nil)?;
                    Ok(1)
                }
            }
        }
        b"paint" => {
            let paint = borrow_tagged(&cell, "Node")?.node.paint();
            match paint {
                Some(paint) => {
                    let ud = create_scripted_paint_data_vm(ctx, paint)?;
                    ctx.push(ud)?;
                    Ok(1)
                }
                None => {
                    ctx.push(vm::Value::Nil)?;
                    Ok(1)
                }
            }
        }
        _ => push_cached_method(ctx, NODE_METHODS_KEY, key),
    }
}

fn node_newindex(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_node(ctx)?;
    let key = ctx.value(2)?;
    let vm::Value::String(s) = key else {
        return Err(HostError::new("attempt to assign to invalid field of Node"));
    };
    let bytes = s.as_bytes(ctx)?;
    match bytes.as_slice() {
        b"x" => {
            let value = get_arg::<f32>(ctx, 3)?;
            borrow_tagged_mut(&cell, "Node")?.node.set_x(value);
            Ok(0)
        }
        b"y" => {
            let value = get_arg::<f32>(ctx, 3)?;
            borrow_tagged_mut(&cell, "Node")?.node.set_y(value);
            Ok(0)
        }
        b"position" => {
            let value = ctx.get::<[f32; 3]>(3)?;
            let this = borrow_tagged_mut(&cell, "Node")?;
            this.node.set_x(value[0]);
            this.node.set_y(value[1]);
            Ok(0)
        }
        b"rotation" => {
            let value = get_arg::<f32>(ctx, 3)?;
            borrow_tagged_mut(&cell, "Node")?.node.set_rotation(value);
            Ok(0)
        }
        b"scale" => {
            let value = ctx.get::<[f32; 3]>(3)?;
            let this = borrow_tagged_mut(&cell, "Node")?;
            this.node.set_scale_x(value[0]);
            this.node.set_scale_y(value[1]);
            Ok(0)
        }
        b"scaleX" => {
            let value = get_arg::<f32>(ctx, 3)?;
            borrow_tagged_mut(&cell, "Node")?.node.set_scale_x(value);
            Ok(0)
        }
        b"scaleY" => {
            let value = get_arg::<f32>(ctx, 3)?;
            borrow_tagged_mut(&cell, "Node")?.node.set_scale_y(value);
            Ok(0)
        }
        b"worldTransform" => {
            let mat_cell =
                check_tagged_userdata::<ScriptedMat2D>(ctx, 3, userdata_tags::MAT2D, "Mat2D")?;
            let mat = borrow_tagged(&mat_cell, "Mat2D")?.0;
            borrow_tagged_mut(&cell, "Node")?
                .node
                .set_world_transform(mat);
            Ok(0)
        }
        _ => Err(HostError::new(format!(
            "cannot assign to field '{}' of Node",
            String::from_utf8_lossy(&bytes)
        ))),
    }
}

fn node_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"decompose" => node_decompose(ctx),
        b"asPath" => node_as_path(ctx),
        b"asPaint" => node_as_paint(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of Node",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn node_decompose(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_node(ctx)?;
    let mat_cell = check_tagged_userdata::<ScriptedMat2D>(ctx, 2, userdata_tags::MAT2D, "Mat2D")?;
    let mat = borrow_tagged(&mat_cell, "Mat2D")?.0;
    borrow_tagged_mut(&cell, "Node")?.node.decompose(mat);
    Ok(0)
}

fn node_as_path(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_node(ctx)?;
    let path = borrow_tagged(&cell, "Node")?.node.path();
    match path {
        Some(path) => {
            let ud = create_scripted_path_vm(ctx, ScriptedPath::from_render_raw_path(path))?;
            ctx.push(ud)?;
            Ok(1)
        }
        None => {
            ctx.push(vm::Value::Nil)?;
            Ok(1)
        }
    }
}

fn node_as_paint(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_node(ctx)?;
    let paint = borrow_tagged(&cell, "Node")?.node.paint();
    match paint {
        Some(paint) => {
            let ud = create_scripted_paint_data_vm(ctx, paint)?;
            ctx.push(ud)?;
            Ok(1)
        }
        None => {
            ctx.push(vm::Value::Nil)?;
            Ok(1)
        }
    }
}

/// Appends `added`'s commands to `path` as commands, the way a script's own
/// would be (and as rebuilding the path from its render copy did): the
/// path's contour state follows them, so a later command after a closed
/// contour starts a new one. Copying the buffers alone would leave the state
/// as it was before.
fn append_commands(path: &mut RawPath, added: &nux_render_api::RawPath) {
    use nux_render_api::PathVerb;
    let mut points = added.points().iter();
    for verb in added.verbs() {
        match verb {
            PathVerb::Move => {
                let Some(p) = points.next() else { return };
                path.move_to(p.x, p.y);
            }
            PathVerb::Line => {
                let Some(p) = points.next() else { return };
                path.line_to(p.x, p.y);
            }
            PathVerb::Quad => {
                let (Some(c), Some(p)) = (points.next(), points.next()) else {
                    return;
                };
                path.quad_to(c.x, c.y, p.x, p.y);
            }
            PathVerb::Cubic => {
                let (Some(a), Some(b), Some(p)) = (points.next(), points.next(), points.next())
                else {
                    return;
                };
                path.cubic_to(a.x, a.y, b.x, b.y, p.x, p.y);
            }
            PathVerb::Close => path.close(),
        }
    }
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;
    use crate::luau::Table;
    use crate::vm::{LuaScriptInstance, ScriptVm};
    use nux_render_api::{Aabb, Factory, Mat2D, Renderer};
    use nux_runtime::{ScriptError, ScriptInstance, ScriptListenerInvocation, ScriptViewModel};
    use std::cell::Cell;

    #[test]
    fn add_to_path_holds_destination_path_borrow_across_host_call() {
        #[derive(Clone)]
        struct ReentrantArtboard {
            lua: Lua,
            reentrant_error: Rc<RefCell<Option<String>>>,
            reentrant_succeeded: Rc<Cell<bool>>,
        }
        impl ScriptArtboard for ReentrantArtboard {
            fn retained_handle(&self) -> Box<dyn ScriptArtboard> {
                Box::new(self.clone())
            }
            fn width(&self) -> f32 {
                1.0
            }
            fn height(&self) -> f32 {
                1.0
            }
            fn frame_origin(&self) -> bool {
                false
            }
            fn set_width(&mut self, _: f32) {}
            fn set_height(&mut self, _: f32) {}
            fn set_frame_origin(&mut self, _: bool) {}
            fn bounds(&self) -> Aabb {
                Aabb::new(0.0, 0.0, 1.0, 1.0)
            }
            fn add_to_path(
                &mut self,
                path: &mut nux_render_api::RawPath,
                _: Option<Mat2D>,
            ) -> std::result::Result<(), ScriptError> {
                match self.lua.load("p:reset()").exec() {
                    Ok(()) => self.reentrant_succeeded.set(true),
                    Err(err) => *self.reentrant_error.borrow_mut() = Some(err.to_string()),
                }
                path.move_to(0.0, 0.0);
                path.line_to(0.0, 1.0);
                Ok(())
            }
            fn dispatch_input(
                &mut self,
                _: ScriptMethod,
                _: &ScriptListenerInvocation,
            ) -> std::result::Result<u32, ScriptError> {
                Ok(0)
            }
            fn dispatch_scroll(
                &mut self,
                _: i32,
                _: f32,
                _: f32,
                _: nux_runtime::source::scroll_event::ScrollEvent,
                _: f32,
            ) -> std::result::Result<u32, ScriptError> {
                Ok(0)
            }
            fn instance(
                &self,
                _: Option<ScriptViewModel>,
            ) -> std::result::Result<Box<dyn ScriptArtboard>, ScriptError> {
                Ok(Box::new(self.clone()))
            }
            fn draw(
                &mut self,
                _: &mut dyn Factory,
                _: &mut dyn Renderer,
            ) -> std::result::Result<(), ScriptError> {
                Ok(())
            }
        }

        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let table: Table = vm.lua().load("return {}").eval().unwrap();
        vm.lua().globals().set("t", table.clone()).unwrap();
        let reentrant_error = Rc::new(RefCell::new(None));
        let reentrant_succeeded = Rc::new(Cell::new(false));
        let mut instance = LuaScriptInstance::new(table);
        instance
            .set_artboard_input(
                "board",
                Box::new(ReentrantArtboard {
                    lua: vm.lua().clone(),
                    reentrant_error: Rc::clone(&reentrant_error),
                    reentrant_succeeded: Rc::clone(&reentrant_succeeded),
                }),
            )
            .unwrap();
        let command_count: usize = vm
            .lua()
            .load(
                r#"
                p = Path.new()
                p:moveTo(Vector.xy(10, 10))
                p:lineTo(Vector.xy(20, 20))
                t.board:addToPath(p)
                return #p
                "#,
            )
            .eval()
            .unwrap();
        assert!(
            !reentrant_succeeded.get(),
            "re-entrant p:reset() during addToPath must fail"
        );
        let err = reentrant_error
            .borrow()
            .clone()
            .expect("expected re-entrant Path borrow error");
        assert!(
            err.contains("in use") || err.contains("borrow"),
            "unexpected error: {err}"
        );
        assert_eq!(
            command_count, 4,
            "original 2 commands plus appended 2 commands must both remain on p"
        );
    }

    #[test]
    fn artboard_setters_hold_exclusive_borrow_across_host_callbacks() {
        #[derive(Clone)]
        struct ReentrantSetterArtboard {
            lua: Lua,
            width: Rc<Cell<f32>>,
            reentrant_error: Rc<RefCell<Option<String>>>,
        }
        impl ScriptArtboard for ReentrantSetterArtboard {
            fn retained_handle(&self) -> Box<dyn ScriptArtboard> {
                Box::new(self.clone())
            }
            fn width(&self) -> f32 {
                self.width.get()
            }
            fn height(&self) -> f32 {
                1.0
            }
            fn frame_origin(&self) -> bool {
                false
            }
            fn set_width(&mut self, value: f32) {
                if self.reentrant_error.borrow().is_none() {
                    let err = self
                        .lua
                        .load("t.board.width = 999")
                        .exec()
                        .err()
                        .map(|e| e.to_string());
                    *self.reentrant_error.borrow_mut() = err;
                }
                self.width.set(value);
            }
            fn set_height(&mut self, _: f32) {}
            fn set_frame_origin(&mut self, _: bool) {}
            fn bounds(&self) -> Aabb {
                Aabb::new(0.0, 0.0, 1.0, 1.0)
            }
            fn add_to_path(
                &mut self,
                _: &mut nux_render_api::RawPath,
                _: Option<Mat2D>,
            ) -> std::result::Result<(), ScriptError> {
                Ok(())
            }
            fn dispatch_input(
                &mut self,
                _: ScriptMethod,
                _: &ScriptListenerInvocation,
            ) -> std::result::Result<u32, ScriptError> {
                Ok(0)
            }
            fn dispatch_scroll(
                &mut self,
                _: i32,
                _: f32,
                _: f32,
                _: nux_runtime::source::scroll_event::ScrollEvent,
                _: f32,
            ) -> std::result::Result<u32, ScriptError> {
                Ok(0)
            }
            fn instance(
                &self,
                _: Option<ScriptViewModel>,
            ) -> std::result::Result<Box<dyn ScriptArtboard>, ScriptError> {
                Ok(Box::new(self.clone()))
            }
            fn draw(
                &mut self,
                _: &mut dyn Factory,
                _: &mut dyn Renderer,
            ) -> std::result::Result<(), ScriptError> {
                Ok(())
            }
        }

        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let table: Table = vm.lua().load("return {}").eval().unwrap();
        vm.lua().globals().set("t", table.clone()).unwrap();
        let width = Rc::new(Cell::new(1.0));
        let reentrant_error = Rc::new(RefCell::new(None));
        let mut instance = LuaScriptInstance::new(table);
        instance
            .set_artboard_input(
                "board",
                Box::new(ReentrantSetterArtboard {
                    lua: vm.lua().clone(),
                    width: Rc::clone(&width),
                    reentrant_error: Rc::clone(&reentrant_error),
                }),
            )
            .unwrap();
        vm.lua().load("t.board.width = 42").exec().unwrap();
        assert_eq!(width.get(), 42.0);
        let err = reentrant_error
            .borrow()
            .clone()
            .expect("re-entrant artboard.width write during set_width must fail");
        assert!(
            err.contains("in use") || err.contains("borrow"),
            "unexpected error: {err}"
        );
    }
}
