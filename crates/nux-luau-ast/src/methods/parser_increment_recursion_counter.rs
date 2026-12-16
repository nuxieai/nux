use crate::records::parser::{ParseAbort, Parser};

impl Parser<'_, '_> {
    pub fn increment_recursion_counter(&mut self, context: &str) -> Result<(), ParseAbort> {
        self.recursion_counter = self.recursion_counter.saturating_add(1);

        let limit = nux_luau_common::FInt::LuauRecursionLimit.get();

        if self.recursion_counter > limit as u32 {
            let loc = self.lexer.current().location;
            return Err(self.abort_parse(
                loc,
                alloc::fmt::format(format_args!(
                    "Exceeded allowed recursion depth; simplify your {} to make the code compile",
                    context
                )),
            ));
        }

        Ok(())
    }
}

#[allow(non_snake_case)]
pub fn parser_increment_recursion_counter(
    parser: &mut Parser<'_, '_>,
    context: &str,
) -> Result<(), ParseAbort> {
    parser.increment_recursion_counter(context)
}
