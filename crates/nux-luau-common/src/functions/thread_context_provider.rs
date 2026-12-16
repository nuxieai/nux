use crate::type_aliases::thread_context_provider::ThreadContextProvider;
use std::sync::Mutex;

static HANDLER: Mutex<ThreadContextProvider> = Mutex::new(None);

pub fn get_thread_context_provider() -> ThreadContextProvider {
    *HANDLER.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn set_thread_context_provider(provider: ThreadContextProvider) -> ThreadContextProvider {
    let mut guard = HANDLER.lock().unwrap_or_else(|e| e.into_inner());
    core::mem::replace(&mut *guard, provider)
}
