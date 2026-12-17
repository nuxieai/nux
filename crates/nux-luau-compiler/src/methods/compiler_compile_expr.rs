use crate::enums::type_constant_folding::Type;
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::{AstExprKind, AstExprNode};
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    #[inline(never)]
    fn compile_expr_leaf(
        &mut self,
        node_id: ExprId,
        node: &AstExprNode,
        target: u8,
    ) -> Result<bool, crate::records::compiler::CompileAbort> {
        match node.kind {
            AstExprKind::ConstantNil(_) => {
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_LOADNIL, target, 0, 0);
                Ok(true)
            }
            AstExprKind::ConstantBool(expr_bool) => {
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_LOADB, target, expr_bool.value as u8, 0);
                Ok(true)
            }
            AstExprKind::ConstantNumber(expr_number) => {
                let cid = self.bytecode.add_constant_number(expr_number.value);
                if cid < 0 {
                    return Err(self.abort_compile(
                        node.location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                self.emit_load_k(target, cid);
                Ok(true)
            }
            AstExprKind::ConstantInteger(expr_integer) => {
                let cid = self.bytecode.add_constant_integer(expr_integer.value);
                if cid < 0 {
                    return Err(self.abort_compile(
                        node.location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                self.emit_load_k(target, cid);
                Ok(true)
            }
            AstExprKind::ConstantString(expr_string) => {
                let bytes = self.arena.bytes(expr_string.value);
                let cid = self.bytecode.add_constant_string_bytes(bytes);
                if cid < 0 {
                    return Err(self.abort_compile(
                        node.location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                self.emit_load_k(target, cid);
                Ok(true)
            }
            AstExprKind::Local(expr_local) => {
                let expr_local_id = expr_local.local;
                let expr_local_info = self.arena.local(expr_local_id);
                if nux_luau_common::FFlag::LuauExportValueSyntax.get()
                    && expr_local_info.is_some_and(|local| local.is_exported)
                    && !self.exports.exported_classes.contains(&expr_local_id)
                    && (!nux_luau_common::FFlag::LuauOptimizeExportTable.get()
                        || !self.exports.exported_functions.contains(&expr_local_id))
                {
                    if let Some(local) = expr_local_info {
                        let bytes = self.names.as_bytes(local.name);
                        let cid = self.bytecode.add_constant_string_bytes(bytes);
                        let hash = nux_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash_bytes(bytes) as u8;
                        if cid < 0 {
                            return Err(self.abort_compile(
                                node.location,
                                format_args!(
                                    "Exceeded constant limit; simplify the code to compile"
                                ),
                            ));
                        }
                        let export_local = self.exports.export_table_local_id;
                        let table_reg = self.get_local_reg(export_local);
                        if table_reg >= 0 {
                            self.bytecode.emit_abc(
                                LuauOpcode::LOP_GETTABLEKS,
                                target,
                                table_reg as u8,
                                hash,
                            );
                            self.bytecode.emit_aux(cid as u32);
                        } else {
                            let upval = self.get_upval(export_local)?;
                            self.bytecode
                                .emit_abc(LuauOpcode::LOP_GETUPVAL, target, upval, 0);
                            self.bytecode.emit_abc(
                                LuauOpcode::LOP_GETTABLEKS,
                                target,
                                target,
                                hash,
                            );
                            self.bytecode.emit_aux(cid as u32);
                        }
                    }
                } else {
                    let reg = self.get_expr_local_reg(node_id);
                    if reg >= 0 {
                        if self.options.optimization_level == 0 || target != reg as u8 {
                            self.bytecode
                                .emit_abc(LuauOpcode::LOP_MOVE, target, reg as u8, 0);
                        }
                    } else {
                        LUAU_ASSERT!(expr_local.upvalue);
                        let uid = self.get_upval(expr_local_id)?;
                        self.bytecode
                            .emit_abc(LuauOpcode::LOP_GETUPVAL, target, uid, 0);
                    }
                }
                Ok(true)
            }
            AstExprKind::Global(expr_global) => {
                self.compile_expr_global(node.location, &expr_global, target)?;
                Ok(true)
            }
            AstExprKind::Varargs(_) => {
                self.compile_expr_varargs(node.location, target, 1, false);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    pub fn compile_expr(
        &mut self,
        mut node_id: ExprId,
        target: u8,
        target_temp: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        loop {
            let Some(&node) = self.arena.expr(node_id) else {
                LUAU_ASSERT!(false);
                return Ok(());
            };
            self.set_debug_line_location(&node.location);

            if self.options.coverage_level >= 2 {
                self.bytecode.emit_abc(LuauOpcode::LOP_COVERAGE, 0, 0, 0);
            }

            if let Some(cv) = self.constants.find(&node_id) {
                if cv.r#type != Type::Type_Unknown {
                    let cv = *cv;
                    self.compile_expr_constant(node.location, &cv, target)?;
                    return Ok(());
                }
            }

            match node.kind {
                AstExprKind::Group(expr_group) => {
                    node_id = expr_group.expr;
                    continue;
                }
                AstExprKind::TypeAssertion(expr_assertion) => {
                    node_id = expr_assertion.expr;
                    continue;
                }
                AstExprKind::Instantiate(expr_instantiate) => {
                    node_id = expr_instantiate.expr;
                    continue;
                }
                AstExprKind::ConstantNil(_)
                | AstExprKind::ConstantBool(_)
                | AstExprKind::ConstantNumber(_)
                | AstExprKind::ConstantInteger(_)
                | AstExprKind::ConstantString(_)
                | AstExprKind::Local(_)
                | AstExprKind::Global(_)
                | AstExprKind::Varargs(_) => {
                    self.compile_expr_leaf(node_id, &node, target)?;
                    return Ok(());
                }
                AstExprKind::Call(call_id) => {
                    if let Some(&expr_call) = self.arena.expr_call(call_id) {
                        let mult_ret = target_temp
                            && self.reg_top != 0
                            && u32::from(target) == self.reg_top.saturating_sub(1);
                        self.compile_expr_call(
                            node_id,
                            node.location,
                            &expr_call,
                            target,
                            1,
                            mult_ret,
                            false,
                        )?;
                    }
                    return Ok(());
                }
                AstExprKind::IndexName(idx_id) => {
                    if let Some(&expr_index_name) = self.arena.expr_index_name(idx_id) {
                        self.compile_expr_index_name(
                            node.location,
                            &expr_index_name,
                            target,
                            target_temp,
                        )?;
                    }
                    return Ok(());
                }
                AstExprKind::IndexExpr(expr_index_expr) => {
                    self.compile_expr_index_expr(node.location, &expr_index_expr, target)?;
                    return Ok(());
                }
                AstExprKind::Function(func_id) => {
                    self.compile_expr_function(func_id, target)?;
                    return Ok(());
                }
                AstExprKind::Table(expr_table) => {
                    self.compile_expr_table(
                        node_id,
                        node.location,
                        &expr_table,
                        target,
                        target_temp,
                    )?;
                    return Ok(());
                }
                AstExprKind::Unary(expr_unary) => {
                    self.compile_expr_unary(node.location, &expr_unary, target)?;
                    return Ok(());
                }
                AstExprKind::Binary(expr_binary) => {
                    self.compile_expr_binary(
                        node_id,
                        node.location,
                        &expr_binary,
                        target,
                        target_temp,
                    )?;
                    return Ok(());
                }
                AstExprKind::IfElse(expr_if_else) => {
                    self.compile_expr_if_else(node.location, &expr_if_else, target, target_temp)?;
                    return Ok(());
                }
                AstExprKind::InterpString(interp_string) => {
                    self.compile_expr_interp_string(
                        node.location,
                        &interp_string,
                        target,
                        target_temp,
                    )?;
                    return Ok(());
                }
                AstExprKind::Error(_) => {
                    LUAU_ASSERT!(false);
                    return Ok(());
                }
            }
        }
    }
}
