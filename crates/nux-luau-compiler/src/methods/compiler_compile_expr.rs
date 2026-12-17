use crate::enums::type_constant_folding::Type;
use crate::functions::sref_compiler_alt_c::with_ast_array_bytes;
use crate::records::compile_error::CompileError;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_constant_bool::AstExprConstantBool;
use nux_luau_ast::records::ast_expr_constant_integer::AstExprConstantInteger;
use nux_luau_ast::records::ast_expr_constant_nil::AstExprConstantNil;
use nux_luau_ast::records::ast_expr_constant_number::AstExprConstantNumber;
use nux_luau_ast::records::ast_expr_constant_string::AstExprConstantString;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_expr_group::AstExprGroup;
use nux_luau_ast::records::ast_expr_if_else::AstExprIfElse;
use nux_luau_ast::records::ast_expr_index_expr::AstExprIndexExpr;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_expr_instantiate::AstExprInstantiate;
use nux_luau_ast::records::ast_expr_interp_string::AstExprInterpString;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_expr_table::AstExprTable;
use nux_luau_ast::records::ast_expr_type_assertion::AstExprTypeAssertion;
use nux_luau_ast::records::ast_expr_unary::AstExprUnary;
use nux_luau_ast::records::ast_expr_varargs::AstExprVarargs;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    #[inline(never)]
    fn compile_expr_leaf(
        &mut self,
        node: *mut AstExpr,
        target: u8,
    ) -> Result<bool, crate::records::compiler::CompileAbort> {
        unsafe {
            if nux_luau_ast::rtti::ast_node_is::<AstExprConstantNil>(&*(node as *mut AstNode)) {
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_LOADNIL, target, 0, 0);
                return Ok(true);
            }

            let expr_bool =
                nux_luau_ast::rtti::ast_node_as::<AstExprConstantBool>(node as *mut AstNode);
            if !expr_bool.is_null() {
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_LOADB, target, (*expr_bool).value as u8, 0);
                return Ok(true);
            }

            let expr_number =
                nux_luau_ast::rtti::ast_node_as::<AstExprConstantNumber>(node as *mut AstNode);
            if !expr_number.is_null() {
                let cid = self.bytecode.add_constant_number((*expr_number).value);
                if cid < 0 {
                    return Err(self.abort_compile(
                        (*expr_number).base.base.location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                self.emit_load_k(target, cid);
                return Ok(true);
            }

            let expr_integer =
                nux_luau_ast::rtti::ast_node_as::<AstExprConstantInteger>(node as *mut AstNode);
            if !expr_integer.is_null() {
                let cid = self.bytecode.add_constant_integer((*expr_integer).value);
                if cid < 0 {
                    return Err(self.abort_compile(
                        (*expr_integer).base.base.location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                self.emit_load_k(target, cid);
                return Ok(true);
            }

            let expr_string =
                nux_luau_ast::rtti::ast_node_as::<AstExprConstantString>(node as *mut AstNode);
            if !expr_string.is_null() {
                let cid = with_ast_array_bytes((*expr_string).value, |bytes| {
                    self.bytecode.add_constant_string_bytes(bytes)
                });
                if cid < 0 {
                    return Err(self.abort_compile(
                        (*expr_string).base.base.location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                self.emit_load_k(target, cid);
                return Ok(true);
            }

            let expr_local = nux_luau_ast::rtti::ast_node_as::<AstExprLocal>(node as *mut AstNode);
            if !expr_local.is_null() {
                let expr_local_id = (*expr_local).local;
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
                                (*expr_local).base.base.location,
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
                    let reg = self.get_expr_local_reg(node);
                    if reg >= 0 {
                        if self.options.optimization_level == 0 || target != reg as u8 {
                            self.bytecode
                                .emit_abc(LuauOpcode::LOP_MOVE, target, reg as u8, 0);
                        }
                    } else {
                        LUAU_ASSERT!((*expr_local).upvalue);
                        let uid = self.get_upval(expr_local_id)?;
                        self.bytecode
                            .emit_abc(LuauOpcode::LOP_GETUPVAL, target, uid, 0);
                    }
                }
                return Ok(true);
            }

            let expr_global =
                nux_luau_ast::rtti::ast_node_as::<AstExprGlobal>(node as *mut AstNode);
            if !expr_global.is_null() {
                self.compile_expr_global(expr_global, target)?;
                return Ok(true);
            }

            let expr_varargs =
                nux_luau_ast::rtti::ast_node_as::<AstExprVarargs>(node as *mut AstNode);
            if !expr_varargs.is_null() {
                self.compile_expr_varargs(expr_varargs, target, 1, false);
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn compile_expr(
        &mut self,
        mut node: *mut AstExpr,
        target: u8,
        target_temp: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        loop {
            self.set_debug_line_ast_node(node as *mut AstNode);

            unsafe {
                if self.options.coverage_level >= 2 && self.needs_coverage(node as *mut AstNode) {
                    self.bytecode.emit_abc(LuauOpcode::LOP_COVERAGE, 0, 0, 0);
                }

                if let Some(cv) = self.constants.find(&node) {
                    if cv.r#type != Type::Type_Unknown {
                        let cv = *cv;
                        self.compile_expr_constant(node, &cv, target)?;
                        return Ok(());
                    }
                }

                let expr_group =
                    nux_luau_ast::rtti::ast_node_as::<AstExprGroup>(node as *mut AstNode);
                if !expr_group.is_null() {
                    node = (*expr_group).expr;
                    continue;
                }

                if self.compile_expr_leaf(node, target)? {
                    return Ok(());
                }

                let expr_call =
                    nux_luau_ast::rtti::ast_node_as::<AstExprCall>(node as *mut AstNode);
                if !expr_call.is_null() {
                    let mult_ret = target_temp
                        && self.reg_top != 0
                        && u32::from(target) == self.reg_top.saturating_sub(1);
                    self.compile_expr_call(expr_call, target, 1, mult_ret, false)?;
                    return Ok(());
                }

                let expr_index_name =
                    nux_luau_ast::rtti::ast_node_as::<AstExprIndexName>(node as *mut AstNode);
                if !expr_index_name.is_null() {
                    self.compile_expr_index_name(expr_index_name, target, target_temp)?;
                    return Ok(());
                }

                let expr_index_expr =
                    nux_luau_ast::rtti::ast_node_as::<AstExprIndexExpr>(node as *mut AstNode);
                if !expr_index_expr.is_null() {
                    self.compile_expr_index_expr(expr_index_expr, target)?;
                    return Ok(());
                }

                let expr_function =
                    nux_luau_ast::rtti::ast_node_as::<AstExprFunction>(node as *mut AstNode);
                if !expr_function.is_null() {
                    self.compile_expr_function(expr_function, target)?;
                    return Ok(());
                }

                let expr_table =
                    nux_luau_ast::rtti::ast_node_as::<AstExprTable>(node as *mut AstNode);
                if !expr_table.is_null() {
                    self.compile_expr_table(expr_table, target, target_temp)?;
                    return Ok(());
                }

                let expr_unary =
                    nux_luau_ast::rtti::ast_node_as::<AstExprUnary>(node as *mut AstNode);
                if !expr_unary.is_null() {
                    self.compile_expr_unary(expr_unary, target)?;
                    return Ok(());
                }

                let expr_binary =
                    nux_luau_ast::rtti::ast_node_as::<AstExprBinary>(node as *mut AstNode);
                if !expr_binary.is_null() {
                    self.compile_expr_binary(expr_binary, target, target_temp)?;
                    return Ok(());
                }

                let expr_assertion =
                    nux_luau_ast::rtti::ast_node_as::<AstExprTypeAssertion>(node as *mut AstNode);
                if !expr_assertion.is_null() {
                    node = (*expr_assertion).expr;
                    continue;
                }

                let expr_if_else =
                    nux_luau_ast::rtti::ast_node_as::<AstExprIfElse>(node as *mut AstNode);
                if !expr_if_else.is_null() {
                    self.compile_expr_if_else(expr_if_else, target, target_temp)?;
                    return Ok(());
                }

                let interp_string =
                    nux_luau_ast::rtti::ast_node_as::<AstExprInterpString>(node as *mut AstNode);
                if !interp_string.is_null() {
                    self.compile_expr_interp_string(interp_string, target, target_temp)?;
                    return Ok(());
                }

                let expr_instantiate =
                    nux_luau_ast::rtti::ast_node_as::<AstExprInstantiate>(node as *mut AstNode);
                if !expr_instantiate.is_null() {
                    node = (*expr_instantiate).expr;
                    continue;
                }
            }

            LUAU_ASSERT!(false);

            return Ok(());
        }
    }
}
