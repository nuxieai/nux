//! Slim non-legacy `Context` userdata (replaces `view_model.rs` when
//! `legacy-runtime` is disabled in shipping `nux-capi` builds).
//! Preserves 100% of GPU Canvas Ore (`gpuCanvas`, `shader`, `gpuTarget`,
//! `features`, `pixelRatio`), 2D `canvas`, `image`, `blob`, `decodeImage`,
//! `audio`, and `markNeedsUpdate`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::gpu_canvas::GpuCanvasContextBindings;
use crate::luau::{Buffer, Error, Lua, Result, Table, UserData, UserDataMethods, Value};
use nuxie_runtime::{ScriptViewModel, ScriptedContextSource};

#[derive(Clone, Default)]
pub(super) struct ScriptedPropertyListenerOwner {
    pub(super) audio_processors: super::lua_audio_processors::ProcessorOwner,
}

impl ScriptedPropertyListenerOwner {
    pub(super) fn dispose(&self) {
        self.audio_processors.dispose();
    }
}

#[derive(Clone, Default)]
pub(super) struct ScriptViewModelFrameContext {
    current_owner: Rc<RefCell<Option<ScriptedPropertyListenerOwner>>>,
}

pub(super) struct ScriptedPropertyOwnerScope {
    current_owner: Rc<RefCell<Option<ScriptedPropertyListenerOwner>>>,
    previous: Option<ScriptedPropertyListenerOwner>,
}

impl Drop for ScriptedPropertyOwnerScope {
    fn drop(&mut self) {
        if let Ok(mut current) = self.current_owner.try_borrow_mut() {
            *current = self.previous.take();
        }
    }
}

impl ScriptViewModelFrameContext {
    pub(super) fn for_lua(lua: &Lua) -> Self {
        lua.app_data_ref::<Self>()
            .map(|ctx| ctx.clone())
            .unwrap_or_default()
    }

    pub(super) fn enter_owner(
        &self,
        owner: ScriptedPropertyListenerOwner,
    ) -> ScriptedPropertyOwnerScope {
        let previous = self
            .current_owner
            .try_borrow_mut()
            .ok()
            .and_then(|mut slot| slot.replace(owner));
        ScriptedPropertyOwnerScope {
            current_owner: Rc::clone(&self.current_owner),
            previous,
        }
    }

    pub(super) fn audio_processor_owner(
        &self,
    ) -> Option<super::lua_audio_processors::ProcessorOwner> {
        self.current_owner
            .try_borrow()
            .ok()
            .and_then(|slot| slot.as_ref().map(|owner| owner.audio_processors.clone()))
    }
}

pub(super) struct ScriptedContext {
    alive: Rc<Cell<bool>>,
    source: Rc<RefCell<Option<ScriptedContextSource>>>,
    mark_needs_update_requested: Rc<Cell<bool>>,
    gpu_canvas: Option<GpuCanvasContextBindings>,
    listener_owner: ScriptedPropertyListenerOwner,
}

impl ScriptedContext {
    #[cfg(test)]
    pub(super) fn new(
        lua: &Lua,
        model: Rc<RefCell<Option<ScriptViewModel>>>,
        parents: Vec<Option<ScriptViewModel>>,
        missing_requested_data: Rc<Cell<bool>>,
        gpu_canvas: Option<GpuCanvasContextBindings>,
    ) -> Self {
        Self::new_with_lifetime(
            lua,
            model,
            Rc::new(Cell::new(false)),
            parents,
            missing_requested_data,
            gpu_canvas,
            Rc::new(Cell::new(true)),
        )
    }

    pub(super) fn new_with_lifetime(
        _lua: &Lua,
        _model: Rc<RefCell<Option<ScriptViewModel>>>,
        _context_present: Rc<Cell<bool>>,
        _parents: Vec<Option<ScriptViewModel>>,
        _missing_requested_data: Rc<Cell<bool>>,
        gpu_canvas: Option<GpuCanvasContextBindings>,
        alive: Rc<Cell<bool>>,
    ) -> Self {
        Self {
            alive,
            source: Rc::new(RefCell::new(None)),
            mark_needs_update_requested: Rc::new(Cell::new(false)),
            gpu_canvas,
            listener_owner: ScriptedPropertyListenerOwner::default(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn new_with_lifetime_and_source(
        lua: &Lua,
        model: Rc<RefCell<Option<ScriptViewModel>>>,
        context_present: Rc<Cell<bool>>,
        parents: Vec<Option<ScriptViewModel>>,
        source: Rc<RefCell<Option<ScriptedContextSource>>>,
        missing_requested_data: Rc<Cell<bool>>,
        gpu_canvas: Option<GpuCanvasContextBindings>,
        alive: Rc<Cell<bool>>,
    ) -> Self {
        let mut ctx = Self::new_with_lifetime(
            lua,
            model,
            context_present,
            parents,
            missing_requested_data,
            gpu_canvas,
            alive,
        );
        ctx.source = source;
        ctx
    }

    pub(super) fn listener_owner(&self) -> ScriptedPropertyListenerOwner {
        self.listener_owner.clone()
    }

    pub(super) fn mark_needs_update_requested(&self) -> Rc<Cell<bool>> {
        Rc::clone(&self.mark_needs_update_requested)
    }

    pub(super) fn source(&self) -> Rc<RefCell<Option<ScriptedContextSource>>> {
        Rc::clone(&self.source)
    }

    pub(super) fn clear_scripted_object(&self) {}

    pub(super) fn set_parents(&mut self, _parents: Vec<Option<ScriptViewModel>>) {}

    pub(super) fn failed_generator(&self) {
        self.alive.set(false);
    }

    fn require_live(&self, method: &str) -> Result<()> {
        if self.alive.get() {
            Ok(())
        } else {
            Err(Error::runtime(format!(
                "Context:{method}() called after script context expired"
            )))
        }
    }
}

impl UserData for ScriptedContext {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("viewModel", |_, this, ()| {
            this.require_live("viewModel")?;
            Ok(Value::Nil)
        });
        methods.add_method("rootViewModel", |_, this, ()| {
            this.require_live("rootViewModel")?;
            Ok(Value::Nil)
        });
        methods.add_method("dataContext", |_, this, ()| {
            this.require_live("dataContext")?;
            Ok(Value::Nil)
        });
        methods.add_method("markNeedsUpdate", |_, this, ()| {
            this.require_live("markNeedsUpdate")?;
            this.mark_needs_update_requested.set(true);
            Ok(())
        });
        methods.add_method("image", |lua, this, name: String| {
            this.require_live("image")?;
            let Some(identity) = super::lua_image::script_image_asset_named(lua, &name) else {
                super::lua_image::report_image_lookup_miss(lua, &name, false);
                return Ok(Value::Nil);
            };
            match super::lua_image::create_asset_image(lua, identity)? {
                Some(ud) => Ok(Value::UserData(ud)),
                None => {
                    super::lua_image::report_image_lookup_miss(lua, &name, true);
                    Ok(Value::Nil)
                }
            }
        });
        methods.add_method("blob", |lua, this, name: String| {
            this.require_live("blob")?;
            super::lua_blob::ScriptedBlobAssets::lookup(lua, &name)
        });
        methods.add_method("decodeImage", |lua, this, encoded: Buffer| {
            this.require_live("decodeImage")?;
            super::lua_image_decode::start(lua, encoded)
        });
        methods.add_method("audio", |lua, this, name: String| {
            this.require_live("audio")?;
            super::lua_audio::ScriptedAudioAssets::lookup(lua, &name)
        });
        methods.add_method_lent(
            "canvas",
            |lua, this, mut loan, descriptor: Option<Table>| {
                this.require_live("canvas")?;
                let bindings = super::lua_renderer_library::RendererBindings::for_lua(lua)
                    .ok_or_else(|| {
                        Error::runtime(
                            "context:canvas() requires a RenderContext — call setRenderContext() first",
                        )
                    })?;
                let (width, height) = match descriptor {
                    Some(descriptor) => (
                        descriptor
                            .get_with::<Option<u32>>(
                                crate::luau::reborrow_loan(&mut loan),
                                "width",
                            )?
                            .unwrap_or(0),
                        descriptor
                            .get_with::<Option<u32>>(
                                crate::luau::reborrow_loan(&mut loan),
                                "height",
                            )?
                            .unwrap_or(0),
                    ),
                    None => (0, 0),
                };
                super::lua_canvas::ScriptedCanvas::create(lua, bindings, width, height)
                    .map(Value::UserData)
            },
        );
        methods.add_method_lent(
            "gpuCanvas",
            |lua, this, mut loan, descriptor: Option<Table>| {
                this.require_live("gpuCanvas")?;
                let gpu_canvas = this
                    .gpu_canvas
                    .as_ref()
                    .ok_or_else(|| Error::runtime("GPU-canvas context is unavailable"))?;
                let (width, height) = match descriptor {
                    Some(descriptor) => (
                        descriptor
                            .get_with::<Option<u32>>(
                                crate::luau::reborrow_loan(&mut loan),
                                "width",
                            )?
                            .unwrap_or(0),
                        descriptor
                            .get_with::<Option<u32>>(
                                crate::luau::reborrow_loan(&mut loan),
                                "height",
                            )?
                            .unwrap_or(0),
                    ),
                    None => (0, 0),
                };
                gpu_canvas.canvas_userdata_with_size(lua, width, height)
            },
        );
        methods.add_method("pixelRatio", |lua, this, ()| {
            this.require_live("pixelRatio")?;
            Ok(super::script_pixel_ratio(lua))
        });
        methods.add_method("gpuTarget", |lua, this, ()| {
            this.require_live("gpuTarget")?;
            crate::gpu_canvas::ore::target_userdata(lua)
        });
        methods.add_method("features", |lua, this, ()| {
            this.require_live("features")?;
            super::lua_renderer_library::RendererBindings::for_lua(lua)
                .unwrap_or_default()
                .gpu_features(lua)
        });
        methods.add_method("shader", |lua, this, name: String| {
            this.require_live("shader")?;
            let gpu_canvas = this
                .gpu_canvas
                .as_ref()
                .ok_or_else(|| Error::runtime("GPU-canvas context is unavailable"))?;
            gpu_canvas.shader_userdata(lua, name)
        });
    }
}

pub(super) fn create_scripted_view_model(_lua: &Lua, _model: ScriptViewModel) -> Result<Table> {
    Err(Error::runtime(
        "ViewModel scripting is retired in nux-engine",
    ))
}

pub(super) fn model_from_table(_table: &Table) -> Result<ScriptViewModel> {
    Err(Error::runtime(
        "ViewModel scripting is retired in nux-engine",
    ))
}

pub(super) fn install_property_binding_support(_lua: &Lua) -> Result<()> {
    Ok(())
}

pub(super) fn install_data_global(
    _lua: &Lua,
    _models: &BTreeMap<String, ScriptViewModel>,
) -> Result<()> {
    Ok(())
}
