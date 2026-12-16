use crate::records::parser::Parser;
use nux_luau_common::macros::luau_noinline::LUAU_NOINLINE;

impl Parser<'_, '_> {
    LUAU_NOINLINE! {
        pub fn report_ambiguous_call_error(&mut self) -> Result<(), crate::records::parser::ParseAbort> {
            self.report(
                self.lexer.current().location,
                format_args!(
                    "Ambiguous syntax: this looks like an argument list for a function call, but could also be a start of new statement; use ';' to separate statements"
                ),
            )?;
        Ok(())
        }
    }
}
