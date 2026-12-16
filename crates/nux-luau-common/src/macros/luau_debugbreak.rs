#[cold]
#[inline(never)]
pub fn luau_debugbreak() {
    panic!("LUAU_DEBUGBREAK");
}

#[allow(non_snake_case)]
#[macro_export]
macro_rules! LUAU_DEBUGBREAK {
    () => {
        $crate::macros::luau_debugbreak::luau_debugbreak();
    };
}

pub use LUAU_DEBUGBREAK;
