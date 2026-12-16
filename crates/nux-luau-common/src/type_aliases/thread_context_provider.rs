use crate::records::thread_context::ThreadContext;
use alloc::rc::Rc;
use core::cell::RefCell;

/// Thread-bound shared handle to a [`ThreadContext`].
///
/// Using `Rc<RefCell<ThreadContext>>` keeps trace scopes `!Send`/`!Sync` and
/// guarantees each scope closes on the exact context buffer that opened it,
/// even if a custom provider switches contexts on the same thread before drop.
pub type ThreadContextHandle = Rc<RefCell<ThreadContext>>;

/// Custom thread-context provider invoked by `get_thread_context` to select
/// the [`ThreadContextHandle`] for the current thread.
pub type ThreadContextProvider = Option<fn() -> ThreadContextHandle>;
