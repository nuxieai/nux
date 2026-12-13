//! Nuxie-owned video properties. Luau never owns a decoder or source acquisition.
use crate::luau::{Error, UserData, UserDataMethods};
use std::{cell::Cell, rc::Rc};

pub(super) struct ScriptVideoControllerUserData {
    controller: Rc<dyn nuxie_runtime::ScriptVideoController>,
    alive: Rc<Cell<bool>>,
    needs_update: Rc<Cell<bool>>,
}

impl ScriptVideoControllerUserData {
    pub(super) fn new(
        controller: Rc<dyn nuxie_runtime::ScriptVideoController>,
        alive: Rc<Cell<bool>>,
        needs_update: Rc<Cell<bool>>,
    ) -> Self {
        Self {
            controller,
            alive,
            needs_update,
        }
    }

    fn ensure_alive(&self) -> Result<(), Error> {
        if !self.alive.get() {
            return Err(Error::RuntimeError(
                "video context has been disposed".into(),
            ));
        }
        if !self.controller.is_alive() {
            return Err(Error::RuntimeError(
                "video occurrence is unavailable".into(),
            ));
        }
        Ok(())
    }
}

impl UserData for ScriptVideoControllerUserData {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("duration", |_, this, ()| {
            this.ensure_alive()?;
            Ok(this.controller.duration())
        });
        methods.add_method("play", |_, this, ()| {
            this.ensure_alive()?;
            this.controller.play();
            this.needs_update.set(true);
            Ok(())
        });
        methods.add_method("pause", |_, this, ()| {
            this.ensure_alive()?;
            this.controller.pause();
            this.needs_update.set(true);
            Ok(())
        });
        methods.add_method("seek", |_, this, seconds: f64| {
            this.ensure_alive()?;
            this.controller.seek(seconds);
            this.needs_update.set(true);
            Ok(())
        });
        methods.add_method("setRate", |_, this, rate: f32| {
            this.ensure_alive()?;
            this.controller.set_rate(rate);
            this.needs_update.set(true);
            Ok(())
        });
        methods.add_method("setVolume", |_, this, volume: f32| {
            this.ensure_alive()?;
            this.controller.set_volume(volume);
            this.needs_update.set(true);
            Ok(())
        });
        methods.add_method("setMuted", |_, this, muted: bool| {
            this.ensure_alive()?;
            this.controller.set_muted(muted);
            this.needs_update.set(true);
            Ok(())
        });
        methods.add_method("setLooping", |_, this, enabled: bool| {
            this.ensure_alive()?;
            this.controller.set_looping(enabled);
            this.needs_update.set(true);
            Ok(())
        });
        methods.add_method("setLoopRange", |_, this, (start, end): (f64, f64)| {
            this.ensure_alive()?;
            this.controller.set_loop_range(start, end);
            this.needs_update.set(true);
            Ok(())
        });
        methods.add_method("image", |lua, this, ()| {
            this.ensure_alive()?;
            lua.create_userdata(super::lua_image::ScriptedImage::from_video_controller(
                Rc::clone(&this.controller),
            ))
        });
        methods.add_method("caption", |_, this, ()| {
            this.ensure_alive()?;
            Ok(this.controller.caption())
        });
        methods.add_method("position", |_, this, ()| {
            this.ensure_alive()?;
            Ok(this.controller.position())
        });
        methods.add_method("state", |_, this, ()| {
            this.ensure_alive()?;
            Ok(this.controller.state())
        });
        methods.add_method("isResourceLimited", |_, this, ()| {
            this.ensure_alive()?;
            Ok(this.controller.is_resource_limited())
        });
        methods.add_method("wantsPlay", |_, this, ()| {
            this.ensure_alive()?;
            Ok(this.controller.wants_play())
        });
        methods.add_method("nextEvent", |_, this, ()| {
            this.ensure_alive()?;
            Ok(this.controller.next_event())
        });
    }
}
