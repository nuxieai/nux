use crate::records::compiler::Compiler;
use nuxie_luau_ast::records::ast_local::AstLocal;
use nuxie_luau_ast::records::location::Location;
use nuxie_luau_common::functions::vformat::vformat;
use nuxie_luau_common::macros::luau_noinline::LUAU_NOINLINE;

impl Compiler {
    pub fn check_exported_local(&mut self, local: *mut AstLocal, location: &Location) {
        unsafe {
            if (*local).is_exported {
                if !self.at_top_level() {
                    // C++ `CompileError::raise(...)`: throw a typed CompileError, not a String.
                    crate::records::compile_error::CompileError::raise(
                        location,
                        format_args!("'export' may only be applied to top-level statements"),
                    );
                }
            }
        }
    }
}
