use crate::enums::kind::Kind;
use crate::records::compiler::Compiler;
use crate::records::l_value::LValue;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash_bytes;
use nux_luau_common::enums::luau_bytecode_type::{LBC_TYPE_NUMBER, LBC_TYPE_TABLE};
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_l_value_use(
        &mut self,
        lv: &LValue,
        reg: u8,
        set: bool,
        target_expr: ExprId,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        // C++ `compileLValueUse` opens with `setDebugLine(lv.location)` so the store/load
        // instruction is attributed to the index's own location (e.g. the `["d"]` line of
        // `a["b"]["c"]["d"] = 4`), not whatever line was set while compiling the lvalue base.
        self.set_debug_line_location(&lv.location);
        match lv.kind {
            Kind::Kind_Local => {
                if set {
                    self.bytecode.emit_abc(LuauOpcode::LOP_MOVE, lv.reg, reg, 0);
                } else {
                    self.bytecode.emit_abc(LuauOpcode::LOP_MOVE, reg, lv.reg, 0);
                }
            }
            Kind::Kind_Upvalue => {
                if set {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_SETUPVAL, reg, lv.upval, 0);
                } else {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_GETUPVAL, reg, lv.upval, 0);
                }
            }
            Kind::Kind_Global => {
                let bytes = lv.name.as_bytes(self.names, &self.const_strings);
                let cid = self.bytecode.add_constant_string_bytes(bytes);
                let hash = bytecode_builder_get_string_hash_bytes(bytes) as u8;
                if cid < 0 {
                    return Err(self.abort_compile(
                        lv.location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }

                if set {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_SETGLOBAL, reg, 0, hash);
                } else {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_GETGLOBAL, reg, 0, hash);
                }
                self.bytecode.emit_aux(cid as u32);
            }
            Kind::Kind_IndexName => {
                let bytes = lv.name.as_bytes(self.names, &self.const_strings);
                let cid = self.bytecode.add_constant_string_bytes(bytes);
                let hash = bytecode_builder_get_string_hash_bytes(bytes) as u8;
                if cid < 0 {
                    return Err(self.abort_compile(
                        lv.location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }

                if set {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_SETTABLEKS, reg, lv.reg, hash);
                } else {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_GETTABLEKS, reg, lv.reg, hash);
                }
                self.bytecode.emit_aux(cid as u32);

                if let Some(AstExprKind::IndexName(idx_id)) =
                    self.arena.expr(target_expr).map(|n| n.kind)
                {
                    if let Some(target_expr_index_name) = self.arena.expr_index_name(idx_id) {
                        self.hint_temporary_expr_reg_type(
                            target_expr_index_name.expr,
                            lv.reg as i32,
                            LBC_TYPE_TABLE,
                            2,
                        );
                    }
                }
            }
            Kind::Kind_IndexNumber => {
                if set {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_SETTABLEN, reg, lv.reg, lv.number);
                } else {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_GETTABLEN, reg, lv.reg, lv.number);
                }

                if let Some(AstExprKind::IndexExpr(target_expr_index_expr)) =
                    self.arena.expr(target_expr).map(|n| n.kind)
                {
                    self.hint_temporary_expr_reg_type(
                        target_expr_index_expr.expr,
                        lv.reg as i32,
                        LBC_TYPE_TABLE,
                        1,
                    );
                }
            }
            Kind::Kind_IndexExpr => {
                if set {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_SETTABLE, reg, lv.reg, lv.index);
                } else {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_GETTABLE, reg, lv.reg, lv.index);
                }

                if let Some(AstExprKind::IndexExpr(target_expr_index_expr)) =
                    self.arena.expr(target_expr).map(|n| n.kind)
                {
                    self.hint_temporary_expr_reg_type(
                        target_expr_index_expr.expr,
                        lv.reg as i32,
                        LBC_TYPE_TABLE,
                        1,
                    );
                    self.hint_temporary_expr_reg_type(
                        target_expr_index_expr.index,
                        lv.index as i32,
                        LBC_TYPE_NUMBER,
                        1,
                    );
                }
            }
            _ => LUAU_ASSERT!(false),
        }

        Ok(())
    }
}
