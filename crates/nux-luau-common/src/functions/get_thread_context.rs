use crate::functions::thread_context_provider::get_thread_context_provider;
use crate::records::thread_context::ThreadContext;
use crate::type_aliases::thread_context_provider::ThreadContextHandle;
use alloc::rc::Rc;
use core::cell::RefCell;

thread_local! {
    static CONTEXT: ThreadContextHandle = Rc::new(RefCell::new(ThreadContext::thread_context()));
}

pub fn get_thread_context() -> ThreadContextHandle {
    if let Some(provider) = get_thread_context_provider() {
        provider()
    } else {
        CONTEXT.with(Rc::clone)
    }
}

pub fn with_thread_context<R: Default>(f: impl FnOnce(&mut ThreadContext) -> R) -> R {
    let handle = get_thread_context();
    let result = match handle.try_borrow_mut() {
        Ok(mut ctx) => f(&mut ctx),
        Err(_) => R::default(),
    };
    result
}

#[cfg(test)]
mod tests {
    use super::{get_thread_context, with_thread_context};
    use crate::functions::thread_context_provider::set_thread_context_provider;
    use crate::records::thread_context::ThreadContext;
    use crate::type_aliases::thread_context_provider::ThreadContextHandle;
    use alloc::rc::Rc;
    use core::cell::{Cell, RefCell};

    thread_local! {
        static CTX_A: ThreadContextHandle = Rc::new(RefCell::new(ThreadContext::thread_context()));
        static CTX_B: ThreadContextHandle = Rc::new(RefCell::new(ThreadContext::thread_context()));
        static USE_B: Cell<bool> = const { Cell::new(false) };
    }

    fn switching_provider() -> ThreadContextHandle {
        if USE_B.with(Cell::get) {
            CTX_B.with(Rc::clone)
        } else {
            CTX_A.with(Rc::clone)
        }
    }

    static PROVIDER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn with_thread_context_and_scope_honor_switching_provider() {
        let _guard = PROVIDER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        USE_B.with(|flag| flag.set(false));
        let prev = set_thread_context_provider(Some(switching_provider));

        let observed = with_thread_context(|ctx| {
            ctx.thread_id = 777;
            ctx.thread_id
        });
        assert_eq!(observed, 777);
        CTX_A.with(|cell| assert_eq!(cell.borrow().thread_id, 777));

        // Open a Scope while provider selects CTX_A, then switch the provider
        // to CTX_B on the same thread before dropping the Scope.
        CTX_A.with(|cell| cell.borrow_mut().events.clear());
        CTX_B.with(|cell| cell.borrow_mut().events.clear());
        crate::FFlag::DebugLuauTimeTracing.push_test_override(true);

        let scope = crate::records::scope::Scope::scope(1);
        assert!(scope.context.is_some());
        CTX_A.with(|a| assert!(Rc::ptr_eq(scope.context.as_ref().unwrap(), a)));

        USE_B.with(|flag| flag.set(true));
        CTX_B.with(|b| assert!(Rc::ptr_eq(&get_thread_context(), b)));

        drop(scope);

        CTX_A.with(|a| {
            let events = &a.borrow().events;
            #[cfg(feature = "luau_enable_time_trace")]
            assert_eq!(
                events.len(),
                2,
                "enter and leave must both land on opening context CTX_A"
            );
            #[cfg(not(feature = "luau_enable_time_trace"))]
            assert_eq!(events.len(), 1);
        });
        CTX_B.with(|b| {
            assert!(
                b.borrow().events.is_empty(),
                "switched context CTX_B must not receive CTX_A's leave event"
            );
        });

        crate::FFlag::DebugLuauTimeTracing.pop_test_override();
        USE_B.with(|flag| flag.set(false));
        set_thread_context_provider(prev);
    }

    #[test]
    fn scope_created_during_active_borrow_does_not_emit_unpaired_leave() {
        let _guard = PROVIDER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        USE_B.with(|flag| flag.set(false));
        let prev = set_thread_context_provider(Some(switching_provider));
        CTX_A.with(|cell| cell.borrow_mut().events.clear());
        crate::FFlag::DebugLuauTimeTracing.push_test_override(true);

        // Creating a Scope while with_thread_context holds the mutable borrow
        // cannot emit Enter; dropping it afterward must not emit an unpaired Leave.
        let escaped_scope =
            with_thread_context(|_ctx| Some(crate::records::scope::Scope::scope(1)));
        let scope = escaped_scope.expect("scope should be returned");
        assert!(
            scope.context.is_none(),
            "scope that failed to enter must not retain context"
        );
        drop(scope);

        CTX_A.with(|a| {
            assert!(
                a.borrow().events.is_empty(),
                "unentered scope must not emit a leave event on drop"
            );
        });

        crate::FFlag::DebugLuauTimeTracing.pop_test_override();
        set_thread_context_provider(prev);
    }
}
