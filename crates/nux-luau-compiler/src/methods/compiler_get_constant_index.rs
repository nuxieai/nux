use crate::enums::type_constant_folding::Type;
use crate::functions::sref_compiler_alt_c::with_ast_array_bytes;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_constant_index(
        &mut self,
        node: *mut AstExpr,
    ) -> Result<i32, crate::records::compiler::CompileAbort> {
        let Some(&constant) = self.constants.find(&node) else {
            return Ok(-1);
        };
        if constant.r#type == Type::Type_Unknown {
            return Ok(-1);
        }

        let cid = match constant.r#type {
            Type::Type_Nil => self.bytecode.add_constant_nil(),
            Type::Type_Boolean => self.bytecode.add_constant_boolean(constant.data.as_bool()),
            Type::Type_Number => self.bytecode.add_constant_number(constant.data.as_number()),
            Type::Type_Integer => self
                .bytecode
                .add_constant_integer(constant.data.as_integer64()),
            Type::Type_Vectorf => {
                let v = constant.data.as_vectorf();
                self.bytecode.add_constant_vectorf(v[0], v[1], v[2], v[3])
            }
            Type::Type_Vectord => {
                let v = constant.data.as_vectord();
                self.bytecode.add_constant_vectord(v[0], v[1], v[2], v[3])
            }
            Type::Type_String => {
                let string_data = constant.get_string();
                unsafe {
                    with_ast_array_bytes(string_data, |bytes| {
                        self.bytecode.add_constant_string_bytes(bytes)
                    })
                }
            }
            _ => {
                LUAU_ASSERT!(false);
                return Ok(-1);
            }
        };

        if cid < 0 {
            let loc = unsafe { (*node).base.location };
            return Err(self.abort_compile(
                loc,
                core::format_args!("Exceeded constant limit; simplify the code to compile"),
            ));
        }

        Ok(cid)
    }
}
