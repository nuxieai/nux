//! Legacy `CoreHandle` borrow-check hook retained as a zero-cost no-op for `nux-scripting`.

use std::panic::Location;

/// Called by the scripting facade immediately before it runs Lua.
#[doc(hidden)]
#[inline]
pub fn script_entered(_entry: &'static Location<'static>) {}
