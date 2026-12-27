// Direct owner for pinned C++ `src/command_server.cpp`'s scripting render
// context installation (`CommandServer::processCommands`, lines 675-704).
//
// The C++ CommandServer retains one Factory pointer for its full lifetime and
// installs that same pointer on ScriptingContext before File::import. Rust
// retains an owned PersistentFactoryContext instead: every proxy shares the
// same underlying factory identity, and the VM keeps that identity alive.
use std::cell::RefCell;
use std::rc::Rc;

use crate::luau::{Error, Result};
use nux_render_api::{Factory as RenderFactory, PersistentFactoryContext};

#[derive(Clone, Default)]
pub(crate) struct PersistentRenderContext {
    context: Rc<RefCell<Option<PersistentFactoryContext>>>,
}

impl PersistentRenderContext {
    /// Install the VM's one render context before imported script code runs.
    ///
    /// Reinstalling the identical factory is an idempotent integration
    /// adapter for callers whose existing interfaces still carry `factory`.
    /// A different pointer is rejected: backend resources cannot migrate
    /// between the device/factory domains of one scripting VM.
    pub(crate) fn install(&self, factory: &mut dyn RenderFactory) -> Result<bool> {
        let candidate = factory.persistent_context().ok_or_else(|| {
            Error::runtime("scripted files require a PersistentFactory renderer context")
        })?;
        let candidate_identity = candidate.identity();
        let mut installed = crate::SafeRefCell::safe_borrow_mut(&self.context)?;
        match installed.as_ref() {
            None => {
                *installed = Some(candidate);
                Ok(true)
            }
            Some(current) if current.identity() == candidate_identity => Ok(false),
            Some(_) => Err(Error::runtime(
                "scripting VM is already bound to a different persistent render context",
            )),
        }
    }

    /// Re-point a caller-supplied VM at the factory the file imported through.
    ///
    /// An import factory without a persistent context leaves the VM with
    /// none, so the VM's next renderer resource allocation fails with
    /// [`with_factory`](Self::with_factory)'s ordinary error instead of
    /// reaching a factory from another device domain. (The host's
    /// `route_to_import_factory` has no error channel to report it sooner.)
    ///
    /// Returns `true` when the installed factory context changed. Comparing
    /// pointer identities while both `installed` and `candidate` are alive
    /// guarantees ABA-freedom even if a prior factory is dropped and a new
    /// factory is later allocated at the same address.
    pub(crate) fn adopt(&self, factory: &mut dyn RenderFactory) -> bool {
        let candidate = factory.persistent_context();
        if let Ok(mut installed) = self.context.try_borrow_mut() {
            let same = match (installed.as_ref(), candidate.as_ref()) {
                (Some(prev), Some(next)) => prev.identity() == next.identity(),
                (None, None) => true,
                _ => false,
            };
            if same {
                return false;
            }
            *installed = candidate;
            return true;
        }
        false
    }

    /// Verify a callback adapter still carries the factory installed before
    /// import. Callback entry points must never establish ownership.
    pub(crate) fn verify(&self, factory: &mut dyn RenderFactory) -> Result<()> {
        let candidate = factory.persistent_context().ok_or_else(|| {
            Error::runtime("scripted files require a PersistentFactory renderer context")
        })?;
        let installed = crate::SafeRefCell::safe_borrow(&self.context)?;
        match installed.as_ref() {
            Some(current) if current.identity() == candidate.identity() => Ok(()),
            Some(_) => Err(Error::runtime(
                "scripting VM is already bound to a different persistent render context",
            )),
            None => Err(Error::runtime(
                "renderer callback requires the VM's pre-import persistent render context",
            )),
        }
    }

    #[inline(never)]
    fn with_factory_dyn(
        &self,
        f: &mut dyn FnMut(&mut dyn RenderFactory) -> Result<()>,
    ) -> Result<()> {
        let context = crate::SafeRefCell::safe_borrow(&self.context)?.clone();
        let Some(mut context) = context else {
            return Err(Error::runtime(
                "renderer resource allocation requires the VM's persistent render context",
            ));
        };
        f(&mut context)
    }

    #[inline]
    pub(crate) fn with_factory<R>(
        &self,
        f: impl FnOnce(&mut dyn RenderFactory) -> Result<R>,
    ) -> Result<R> {
        let mut f = Some(f);
        let mut out = None;
        self.with_factory_dyn(&mut |factory| {
            if let Some(f) = f.take() {
                out = Some(f(factory)?);
            }
            Ok(())
        })?;
        out.ok_or_else(|| Error::runtime("render factory callback did not run"))
    }

    #[inline(never)]
    fn with_factory_borrowed_dyn(
        &self,
        f: &mut dyn FnMut(&mut dyn RenderFactory) -> Result<()>,
    ) -> Result<()> {
        let context = crate::SafeRefCell::safe_borrow(&self.context)?.clone();
        let Some(context) = context else {
            return Err(Error::runtime(
                "renderer resource allocation requires the VM's persistent render context",
            ));
        };
        context
            .try_with_factory(|factory| f(factory))
            .ok_or_else(|| Error::runtime("persistent render factory is already borrowed"))?
    }

    /// Borrows the concrete factory once without panicking if the host still
    /// holds a borrow; use for leaf factory calls that do not re-enter Lua.
    #[inline]
    pub(crate) fn with_factory_borrowed<R>(
        &self,
        f: impl FnOnce(&mut dyn RenderFactory) -> Result<R>,
    ) -> Result<R> {
        let mut f = Some(f);
        let mut out = None;
        self.with_factory_borrowed_dyn(&mut |factory| {
            if let Some(f) = f.take() {
                out = Some(f(factory)?);
            }
            Ok(())
        })?;
        out.ok_or_else(|| Error::runtime("render factory callback did not run"))
    }

    #[inline(never)]
    fn try_with_factory_dyn(&self, f: &mut dyn FnMut(&mut dyn RenderFactory)) -> bool {
        let Some(context) = self.context.try_borrow().ok().and_then(|c| c.clone()) else {
            return false;
        };
        context.try_with_factory(|factory| f(factory)).is_some()
    }

    /// Run `f` on the installed factory; None, without building
    /// `with_factory`'s error or panicking, when no context is installed or
    /// the concrete factory is already borrowed.
    #[inline]
    pub(crate) fn try_with_factory<R>(
        &self,
        f: impl FnOnce(&mut dyn RenderFactory) -> R,
    ) -> Option<R> {
        let mut f = Some(f);
        let mut out = None;
        self.try_with_factory_dyn(&mut |factory| {
            if let Some(f) = f.take() {
                out = Some(f(factory));
            }
        });
        out
    }

    pub(crate) fn try_render_context(&self) -> Option<PersistentFactoryContext> {
        let context = self.context.try_borrow().ok()?.clone()?;
        context
            .try_with_factory(|factory| {
                if factory.is_render_context() {
                    Some(context.clone())
                } else {
                    factory.render_context()
                }
            })
            .flatten()
    }
}
