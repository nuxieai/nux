#[cold]
#[inline(never)]
pub fn luau_unreachable() -> ! {
    unreachable!("LUAU_UNREACHABLE");
}

#[allow(non_snake_case)]
#[macro_export]
macro_rules! LUAU_UNREACHABLE {
    () => {
        $crate::macros::luau_unreachable::luau_unreachable();
    };
}

pub use LUAU_UNREACHABLE;
