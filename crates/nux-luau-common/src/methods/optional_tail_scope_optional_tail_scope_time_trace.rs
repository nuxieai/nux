use crate::functions::get_clock_microseconds::get_clock_microseconds;
use crate::functions::get_thread_context::get_thread_context;
use crate::records::optional_tail_scope::OptionalTailScope;
use crate::FFlag::DebugLuauTimeTracing;

impl OptionalTailScope {
    #[allow(clippy::self_named_constructors)]
    pub fn optional_tail_scope(token: u16, threshold: u32) -> Self {
        let mut scope = Self {
            context: None,
            token,
            threshold,
            microsec: 0,
            pos: 0,
        };

        if DebugLuauTimeTracing.get() {
            let context = get_thread_context();
            if let Ok(ctx) = context.try_borrow() {
                scope.pos = ctx.events.len() as u32;
            }
            scope.microsec = get_clock_microseconds();
            scope.context = Some(context);
        }

        scope
    }
}
