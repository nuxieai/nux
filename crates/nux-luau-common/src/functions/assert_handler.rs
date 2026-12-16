use crate::type_aliases::assert_handler::AssertHandler;
use std::sync::Mutex;

static HANDLER: Mutex<AssertHandler> = Mutex::new(None);

pub fn get_assert_handler() -> AssertHandler {
    *HANDLER.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn set_assert_handler(handler: AssertHandler) -> AssertHandler {
    let mut guard = HANDLER.lock().unwrap_or_else(|e| e.into_inner());
    core::mem::replace(&mut *guard, handler)
}
