use crate::functions::get_thread_context::get_thread_context;
use crate::records::scope::Scope;
use crate::FFlag::DebugLuauTimeTracing;

impl Scope {
    #[allow(clippy::self_named_constructors)]
    pub fn scope(token: u16) -> Self {
        if !DebugLuauTimeTracing.get() {
            return Scope { context: None };
        }

        let context = get_thread_context();
        let entered = if let Ok(mut ctx) = context.try_borrow_mut() {
            ctx.event_enter_u16(token);
            true
        } else {
            false
        };
        Scope {
            context: entered.then_some(context),
        }
    }
}
