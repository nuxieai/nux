use crate::functions::assert_handler::get_assert_handler;
use crate::macros::luau_noinline::LUAU_NOINLINE;

LUAU_NOINLINE! {
    pub fn assert_call_handler(
        expression: &str,
        file: &str,
        line: i32,
        function: &str,
    ) -> i32 {
        if let Some(handler) = get_assert_handler() {
            return handler(expression, file, line, function);
        }

        #[cfg(feature = "std")]
        {
            eprintln!("LUAU_ASSERT failed: {} ({}:{})", expression, file, line);
        }

        1
    }
}
