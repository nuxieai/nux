use crate::enums::type_constant_folding::Type;
use crate::records::compile_error::CompileError;
use crate::records::compiler::Compiler;
use crate::records::constant::Constant;
use nux_luau_ast::records::ast_expr::AstExpr;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_constant_number(
        &mut self,
        node: *mut AstExpr,
    ) -> Result<i32, crate::records::compiler::CompileAbort> {
        Ok(unsafe {
            let c = self.constants.find(&node);

            if let Some(constant) = c {
                if constant.r#type == Type::Type_Number {
                    let cid = self.bytecode.add_constant_number(constant.data.as_number());
                    if cid < 0 {
                        return Err(self.abort_compile(
                            (*node).base.location,
                            core::format_args!(
                                "Exceeded constant limit; simplify the code to compile"
                            ),
                        ));
                    }
                    return Ok(cid);
                }
            }

            -1
        })
    }
}
