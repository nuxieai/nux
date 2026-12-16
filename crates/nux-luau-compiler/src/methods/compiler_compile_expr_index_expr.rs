use crate::enums::type_constant_folding::Type;
use crate::functions::sref_compiler_alt_c::with_ast_array_bytes;
use crate::records::compiler::Compiler;
use crate::records::constant::Constant;
use crate::records::reg_scope::RegScope;
use nux_luau_ast::records::ast_expr_index_expr::AstExprIndexExpr;
use nux_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash_bytes;
use nux_luau_common::enums::luau_bytecode_type::LuauBytecodeType;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_index_expr(
        &mut self,
        expr: *mut AstExprIndexExpr,
        target: u8,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        unsafe {
            let expr_ref = &*expr;
            let mut rs = self.reg_scope_compiler();
            let cv = self.get_constant(expr_ref.index);

            if cv.r#type == Type::Type_Number
                && cv.data.as_number() >= 1.0
                && cv.data.as_number() <= 256.0
                && (cv.data.as_number() as i32) as f64 == cv.data.as_number()
            {
                let i = (cv.data.as_number() as i32).wrapping_sub(1) as u8;
                let rt = self.compile_expr_auto(expr_ref.expr, &mut rs)?;
                self.set_debug_line_location(&(*expr_ref.index).base.location);
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_GETTABLEN, target, rt, i);
                self.hint_temporary_expr_reg_type(expr_ref.expr, rt as i32, LuauBytecodeType(4), 1);
            } else if cv.r#type == Type::Type_String {
                let (cid, hash) = with_ast_array_bytes(cv.get_string(), |bytes| {
                    (
                        self.bytecode.add_constant_string_bytes(bytes),
                        bytecode_builder_get_string_hash_bytes(bytes) as u8,
                    )
                });
                if cid < 0 {
                    return Err(self.abort_compile(
                        expr_ref.base.base.location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                let rt = self.compile_expr_auto(expr_ref.expr, &mut rs)?;
                self.set_debug_line_location(&(*expr_ref.index).base.location);
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_GETTABLEKS, target, rt, hash);
                self.bytecode.emit_aux(cid as u32);
                self.hint_temporary_expr_reg_type(expr_ref.expr, rt as i32, LuauBytecodeType(4), 2);
            } else {
                let rt = self.compile_expr_auto(expr_ref.expr, &mut rs)?;
                let ri = self.compile_expr_auto(expr_ref.index, &mut rs)?;
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_GETTABLE, target, rt, ri);
                self.hint_temporary_expr_reg_type(expr_ref.expr, rt as i32, LuauBytecodeType(4), 1);
                self.hint_temporary_expr_reg_type(
                    expr_ref.index,
                    ri as i32,
                    LuauBytecodeType(2),
                    1,
                );
            }
        }

        Ok(())
    }
}
