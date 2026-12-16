use crate::type_aliases::thread_context_provider::ThreadContextHandle;

#[allow(non_camel_case_types)]
#[derive(Debug)]
pub struct Scope {
    /// Handle to the exact `ThreadContext` that opened this scope.
    /// `Rc<RefCell<_>>` keeps `Scope` thread-bound (`!Send` / `!Sync`) and
    /// guarantees `event_leave` lands in the same buffer as `event_enter` even
    /// if the active provider switches contexts before drop.
    pub(crate) context: Option<ThreadContextHandle>,
}

impl Drop for Scope {
    fn drop(&mut self) {
        #[cfg(feature = "luau_enable_time_trace")]
        {
            if let Some(context) = self.context.as_ref() {
                if crate::FFlag::DebugLuauTimeTracing.get() {
                    if let Ok(mut ctx) = context.try_borrow_mut() {
                        ctx.event_leave();
                    }
                }
            }
        }
    }
}
