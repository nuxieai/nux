// Translated from:
// /Users/levi/dev/oss/rive-runtime/src/lua/lua_artboards.cpp
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::luau::{
    AnyUserData, Error, Lua, Result, Table, UserData, UserDataFields, UserDataMethods, Value,
    Vector as LuaVector,
};
use nuxie_runtime::{
    ScriptAnimation, ScriptAnimationTime, ScriptArtboard, ScriptMethod, ScriptNode,
};

use nuxie_runtime::source::math::raw_path::RawPath;

use super::lua_mat2d::{ScriptedMat2D, create_mat2d_userdata};
use super::lua_paint::ScriptedPaintData;
use super::lua_path::{ScriptedPath, create_scripted_path};
use super::lua_renderer::ScriptedRenderer;
use super::lua_renderer_library::RendererBindings;
use super::view_model::{create_scripted_view_model, model_from_table};

impl RendererBindings {
    pub(crate) fn create_scripted_artboard(
        &self,
        lua: &Lua,
        artboard: Box<dyn ScriptArtboard>,
    ) -> Result<AnyUserData> {
        lua.create_userdata(ScriptedArtboard::new(artboard, self.clone()))
    }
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
    fn admit(lua: &Lua) -> Result<Self> {
        let live = match lua.try_app_data_ref::<LiveArtboardInstances>()? {
            Some(live) => live.clone(),
            None => {
                let live = LiveArtboardInstances::default();
                lua.try_set_app_data(live.clone())?;
                live
            }
        };
        let count = live.0.get();
        if count >= MAX_ARTBOARD_INSTANCES {
            return Err(Error::runtime(format!(
                "script VM may hold at most {MAX_ARTBOARD_INSTANCES} artboard instances"
            )));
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
    data: RefCell<Option<Value>>,
}

struct ScriptedAnimation {
    owner: Rc<ScriptedArtboardOwner>,
    animation: ScriptAnimation,
}

impl UserData for ScriptedAnimation {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("duration", |_, this| Ok(this.animation.duration()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("advance", |_, this, seconds: f32| {
            let mut animation = this.animation.clone();
            this.owner
                .artboard
                .retained_handle()
                .advance_animation(&mut animation, seconds)
                .map_err(|error| Error::runtime(error.to_string()))
        });
        for (name, mode) in [
            ("setTime", ScriptAnimationTime::Seconds),
            ("setTimeFrames", ScriptAnimationTime::Frames),
            ("setTimePercentage", ScriptAnimationTime::Percentage),
        ] {
            methods.add_method(name, move |_, this, value: f32| {
                let mut animation = this.animation.clone();
                this.owner
                    .artboard
                    .retained_handle()
                    .set_animation_time(&mut animation, value, mode)
                    .map_err(|error| Error::runtime(error.to_string()))
            });
        }
    }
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

impl UserData for ScriptedArtboard {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("width", |_, this| Ok(this.owner.artboard.width()));
        fields.add_field_method_set("width", |_, this, value: f32| {
            this.owner.artboard.retained_handle().set_width(value);
            Ok(())
        });
        fields.add_field_method_get("height", |_, this| Ok(this.owner.artboard.height()));
        fields.add_field_method_set("height", |_, this, value: f32| {
            this.owner.artboard.retained_handle().set_height(value);
            Ok(())
        });
        fields.add_field_method_get("frameOrigin", |_, this| {
            Ok(this.owner.artboard.frame_origin())
        });
        fields.add_field_method_set("frameOrigin", |_, this, value: bool| {
            this.owner
                .artboard
                .retained_handle()
                .set_frame_origin(value);
            Ok(())
        });
        fields.add_field_method_get("data", |lua, this| {
            if let Some(data) = crate::SafeRefCell::safe_borrow(&this.data)?.as_ref() {
                return Ok(data.clone());
            }
            let data = match this.owner.artboard.data() {
                Some(model) => Value::Table(create_scripted_view_model(lua, model)?),
                None => Value::Nil,
            };
            *crate::SafeRefCell::safe_borrow_mut(&this.data)? = Some(data.clone());
            Ok(data)
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("bounds", |_, this, ()| {
            let bounds = this.owner.artboard.bounds();
            Ok((
                LuaVector::new(bounds.min_x, bounds.min_y, 0.0),
                LuaVector::new(bounds.max_x, bounds.max_y, 0.0),
            ))
        });
        methods.add_method(
            "addToPath",
            |lua, this, (path, transform): (AnyUserData, Option<AnyUserData>)| {
                let transform = transform
                    .as_ref()
                    .map(|transform| transform.borrow::<ScriptedMat2D>().map(|value| value.0))
                    .transpose()?;
                let mut path = path.borrow_mut::<ScriptedPath>()?;
                // What the artboard adds, measured on an empty path: the
                // grown path must fit the budget before it grows.
                let mut added = nuxie_render_api::RawPath::default();
                this.owner
                    .artboard
                    .retained_handle()
                    .add_to_path(&mut added, transform)
                    .map_err(|error| Error::runtime(error.to_string()))?;
                // Charged and reserved before the path grows, as every path
                // command is (one more move, which a command after a closed
                // contour injects); the measured commands are then appended
                // as commands, without rebuilding the path.
                path.reserve(
                    lua,
                    added.verbs().len().saturating_add(1),
                    added.points().len().saturating_add(1),
                )?;
                append_commands(&mut path.raw_path, &added);
                path.mark_dirty();
                Ok(())
            },
        );
        for method in [
            ScriptMethod::PointerDown,
            ScriptMethod::PointerMove,
            ScriptMethod::PointerUp,
            ScriptMethod::PointerExit,
            ScriptMethod::GamepadConnected,
            ScriptMethod::GamepadEvent,
            ScriptMethod::GamepadDisconnected,
        ] {
            methods.add_method(method.as_str(), move |_, this, event: AnyUserData| {
                let invocation =
                    super::listener_invocation::artboard_input_invocation(method, &event)?;
                this.owner
                    .artboard
                    .retained_handle()
                    .dispatch_input(method, &invocation)
                    .map_err(|error| Error::runtime(error.to_string()))
            });
        }
        methods.add_method("pointerScroll", |_, this, event: AnyUserData| {
            let event = event.borrow::<super::lua_input::ScriptedScrollEvent>()?;
            this.owner
                .artboard
                .retained_handle()
                .dispatch_scroll(
                    event.id,
                    event.position.x,
                    event.position.y,
                    event.event,
                    event.timestamp,
                )
                .map_err(|error| Error::runtime(error.to_string()))
        });
        methods.add_method("instance", |lua, this, view_model: Option<Table>| {
            let view_model = view_model.as_ref().map(model_from_table).transpose()?;
            let slot = ArtboardInstanceSlot::admit(lua)?;
            let instance = this.bindings.with_factory(|factory| {
                this.owner
                    .artboard
                    .instance_with_factory(view_model, factory)
                    .map_err(|error| Error::runtime(error.to_string()))
            })?;
            lua.create_userdata(ScriptedArtboard::owned(
                ScriptedArtboardOwner {
                    artboard: instance,
                    _slot: Some(slot),
                },
                this.bindings.clone(),
            ))
        });
        methods.add_method("advance", |_, this, seconds: f32| {
            this.owner
                .artboard
                .retained_handle()
                .advance(seconds)
                .map_err(|error| Error::runtime(error.to_string()))
        });
        methods.add_method("animation", |lua, this, name: String| {
            let animation = this
                .owner
                .artboard
                .animation(&name)
                .map_err(|error| Error::runtime(error.to_string()))?;
            Ok(match animation {
                Some(animation) => Value::UserData(lua.create_userdata(ScriptedAnimation {
                    owner: Rc::clone(&this.owner),
                    animation,
                })?),
                None => Value::Nil,
            })
        });
        methods.add_method("node", |lua, this, name: String| {
            let node = this
                .owner
                .artboard
                .node(&name)
                .map_err(|error| Error::runtime(error.to_string()))?;
            Ok(match node {
                Some(node) => Value::UserData(lua.create_userdata(ScriptedNode {
                    node,
                    owner: Some(this.owner.clone()),
                })?),
                None => Value::Nil,
            })
        });
        methods.add_method("propertyKey", |_, this, name: crate::luau::LuaString| {
            Ok(this.owner.artboard.property_key(&name.as_bytes()))
        });
        methods.add_method_lent(
            "drawModulated",
            |_, this, loan, (renderer, key): (AnyUserData, u32)| {
                let scripted_renderer = renderer.borrow::<ScriptedRenderer>()?;
                scripted_renderer.bindings.with_factory(|factory| {
                    scripted_renderer.with_renderer_mut(loan, |renderer| {
                        this.owner
                            .artboard
                            .retained_handle()
                            .draw_modulated(factory, renderer, key)
                            .map_err(|error| Error::runtime(error.to_string()))
                    })
                })
            },
        );
        methods.add_method_lent("draw", |lua, this, loan, (renderer, visitor, context): (AnyUserData, Option<crate::luau::Function>, Value)| {
            let scripted_renderer = renderer.borrow::<ScriptedRenderer>()?;
            if let Some(visitor) = visitor {
                {
                    let _ = (lua, visitor, context);
                    return Err(Error::runtime("artboard draw visitor is not supported"));
                }
            }
            scripted_renderer.bindings.with_factory(|factory| {
                scripted_renderer.with_renderer_mut(loan, |renderer| {
                    this.owner
                        .artboard
                        .retained_handle()
                        .draw(factory, renderer)
                        .map_err(|error| Error::runtime(error.to_string()))
                })
            })
        });
    }
}

pub(super) struct ScriptedNode {
    node: ScriptNode,
    owner: Option<Rc<ScriptedArtboardOwner>>,
}

impl ScriptedNode {
    pub(super) fn new(node: ScriptNode) -> Self {
        Self { node, owner: None }
    }
}

impl UserData for ScriptedNode {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("x", |_, this| Ok(this.node.x()));
        fields.add_field_method_set("x", |_, this, value: f32| {
            this.node.set_x(value);
            Ok(())
        });
        fields.add_field_method_get("y", |_, this| Ok(this.node.y()));
        fields.add_field_method_set("y", |_, this, value: f32| {
            this.node.set_y(value);
            Ok(())
        });
        fields.add_field_method_get("position", |_, this| {
            Ok(LuaVector::new(this.node.x(), this.node.y(), 0.0))
        });
        fields.add_field_method_set("position", |_, this, value: LuaVector| {
            this.node.set_x(value.x());
            this.node.set_y(value.y());
            Ok(())
        });
        fields.add_field_method_get("rotation", |_, this| Ok(this.node.rotation()));
        fields.add_field_method_set("rotation", |_, this, value: f32| {
            this.node.set_rotation(value);
            Ok(())
        });
        fields.add_field_method_get("scale", |_, this| {
            Ok(LuaVector::new(
                this.node.scale_x(),
                this.node.scale_y(),
                0.0,
            ))
        });
        fields.add_field_method_set("scale", |_, this, value: LuaVector| {
            this.node.set_scale_x(value.x());
            this.node.set_scale_y(value.y());
            Ok(())
        });
        fields.add_field_method_get("scaleX", |_, this| Ok(this.node.scale_x()));
        fields.add_field_method_set("scaleX", |_, this, value: f32| {
            this.node.set_scale_x(value);
            Ok(())
        });
        fields.add_field_method_get("scaleY", |_, this| Ok(this.node.scale_y()));
        fields.add_field_method_set("scaleY", |_, this, value: f32| {
            this.node.set_scale_y(value);
            Ok(())
        });
        fields.add_field_method_get("worldTransform", |lua, this| {
            create_mat2d_userdata(lua, this.node.world_transform())
        });
        fields.add_field_method_set("worldTransform", |_, this, value: AnyUserData| {
            this.node
                .set_world_transform(value.borrow::<ScriptedMat2D>()?.0);
            Ok(())
        });
        fields.add_field_method_get("children", |lua, this| {
            let children = this.node.children();
            let table = lua.create_table();
            for (index, child) in (1_usize..).zip(children) {
                table.raw_set(
                    index,
                    lua.create_userdata(Self {
                        node: child,
                        owner: this.owner.clone(),
                    })?,
                )?;
            }
            Ok(table)
        });
        fields.add_field_method_get("parent", |lua, this| {
            Ok(match this.node.parent() {
                Some(parent) => Value::UserData(lua.create_userdata(Self {
                    node: parent,
                    owner: this.owner.clone(),
                })?),
                None => Value::Nil,
            })
        });
        fields.add_field_method_get("paint", |lua, this| {
            Ok(match this.node.paint() {
                Some(paint) => Value::UserData(lua.create_userdata(ScriptedPaintData(paint))?),
                None => Value::Nil,
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("decompose", |_, this, transform: AnyUserData| {
            this.node.decompose(transform.borrow::<ScriptedMat2D>()?.0);
            Ok(())
        });
        methods.add_method("asPath", |lua, this, ()| {
            Ok(match this.node.path() {
                Some(path) => Value::UserData(create_scripted_path(
                    lua,
                    ScriptedPath::from_render_raw_path(path),
                )?),
                None => Value::Nil,
            })
        });
        methods.add_method("asPaint", |lua, this, ()| {
            Ok(match this.node.paint() {
                Some(paint) => Value::UserData(lua.create_userdata(ScriptedPaintData(paint))?),
                None => Value::Nil,
            })
        });
    }
}

/// Literal external-test entry point for scripting_artboard_test.cpp's render
/// producer. Source compilation stays in the test tool; normal builds omit it.
/// `bytecode` is loaded through the VM's own bytecode validation, so it needs
/// no trust marker.
/// Appends `added`'s commands to `path` as commands, the way a script's own
/// would be (and as rebuilding the path from its render copy did): the
/// path's contour state follows them, so a later command after a closed
/// contour starts a new one. Copying the buffers alone would leave the state
/// as it was before.
fn append_commands(path: &mut RawPath, added: &nuxie_render_api::RawPath) {
    use nuxie_render_api::PathVerb;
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
