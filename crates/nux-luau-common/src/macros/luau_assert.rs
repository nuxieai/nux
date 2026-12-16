#[allow(non_snake_case)]
#[macro_export]
macro_rules! LUAU_ASSERT {
    ($expr:expr) => {
        if $crate::macros::luau_assertenabled::LUAU_ASSERTENABLED {
            if !($expr) {
                if $crate::functions::assert_call_handler::assert_call_handler(
                    stringify!($expr),
                    file!(),
                    line!() as i32,
                    "unknown",
                ) != 0
                {
                    $crate::LUAU_DEBUGBREAK!();
                }
            }
        }
    };
    ($expr:expr, $msg:expr) => {
        if $crate::macros::luau_assertenabled::LUAU_ASSERTENABLED {
            if !($expr) {
                if $crate::functions::assert_call_handler::assert_call_handler(
                    concat!(stringify!($expr), " : ", stringify!($msg)),
                    file!(),
                    line!() as i32,
                    "unknown",
                ) != 0
                {
                    $crate::LUAU_DEBUGBREAK!();
                }
            }
        }
    };
}

pub use LUAU_ASSERT;
