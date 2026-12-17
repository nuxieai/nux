use crate::enums::type_constant_folding::Type;
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_constant_number(
        &mut self,
        node: ExprId,
    ) -> Result<i32, crate::records::compiler::CompileAbort> {
        if let Some(constant) = self.constants.find(&node) {
            if constant.r#type == Type::Type_Number {
                let cid = self.bytecode.add_constant_number(constant.data.as_number());
                if cid < 0 {
                    let loc = self.arena.expr_location(node);
                    return Err(self.abort_compile(
                        loc,
                        core::format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                return Ok(cid);
            }
        }

        Ok(-1)
    }
}
