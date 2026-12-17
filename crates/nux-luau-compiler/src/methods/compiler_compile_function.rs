use crate::functions::model_cost_cost_model::model_cost_ast_node_ast_local_usize_dense_hash_map_ast_expr_call_i32_dense_hash_map_ast_expr_constant;
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::FuncId;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::location::Location;
use nux_luau_common::enums::luau_bytecode_type::LBC_TYPE_ANY;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::enums::luau_proto_flag::LuauProtoFlag;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::macros::luau_timetrace_argument::LUAU_TIMETRACE_ARGUMENT;
use nux_luau_common::macros::luau_timetrace_scope::LUAU_TIMETRACE_SCOPE;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_function(
        &mut self,
        func_id: FuncId,
        func_ref: &AstExprFunction,
        protoflags: &mut u8,
    ) -> Result<u32, crate::records::compiler::CompileAbort> {
        LUAU_TIMETRACE_SCOPE!("Compiler::compileFunction", "Compiler");
        if !func_ref.debugname.is_empty() {
            LUAU_TIMETRACE_ARGUMENT!("name", self.names.as_str_lossy(func_ref.debugname));
        }

        LUAU_ASSERT!(!self.functions.contains(&func_id));
        LUAU_ASSERT!(
            self.reg_top == 0
                && self.stack_size == 0
                && self.local_stack.is_empty()
                && self.upvals.is_empty()
        );
        if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
            self.current_function = func_id;
            self.current_function_depth = func_ref.function_depth;
            self.current_function_location = func_ref.location;
        }

        if nux_luau_common::FFlag::LuauExportValueSyntax.get()
            && nux_luau_common::FFlag::LuauOptimizeExportTable.get()
            && self.at_top_level()
        {
            self.build_export_table_shape()?;
        }

        let saved_reg_top = self.reg_top;
        let func_args = self.arena.locals(func_ref.args);
        let self_: usize = usize::from(func_ref.self_.is_some());
        let fid = self
            .bytecode
            .begin_function(self_.saturating_add(func_args.len()) as u8, func_ref.vararg);

        self.set_debug_line_location(&func_ref.location);

        if func_ref.vararg {
            self.bytecode.emit_abc(
                LuauOpcode::LOP_PREPVARARGS,
                self_.saturating_add(func_args.len()) as u8,
                0,
                0,
            );
        }

        let args = self.alloc_reg_loc(
            func_ref.location,
            self_.saturating_add(func_args.len()) as u32,
        )?;
        if func_ref.self_.is_some() {
            self.push_local(func_ref.self_, args, 0)?;
        }
        for (i, &arg) in func_args.iter().enumerate() {
            self.push_local(arg, args.wrapping_add(self_ as u8).wrapping_add(i as u8), 0)?;
        }

        self.arg_count = self.local_stack.len();
        let stat = func_ref.body;
        let mut terminates_early = false;
        self.current_function = func_id;
        self.current_function_depth = func_ref.function_depth;
        self.current_function_location = func_ref.location;

        if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get() && self.at_top_level() {
            self.preallocate_hoisted_classes(stat)?;
        }

        if let Some(block) = self.arena.block(stat) {
            for &body_stat in self.arena.stats(block.body) {
                self.compile_stat(body_stat)?;
                if self.always_terminates(body_stat) {
                    terminates_early = true;
                    break;
                }
            }
        }

        let body_loc = self.arena.block_location(stat);
        if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
            self.set_debug_line_end_location(body_loc);
            if !self.exports.is_empty() && self.at_top_level() {
                self.compile_export_table()?;
            } else if !terminates_early {
                self.close_locals(0);
                self.bytecode.emit_abc(LuauOpcode::LOP_RETURN, 0, 1, 0);
            }
        } else if !terminates_early {
            self.set_debug_line_end_location(body_loc);
            self.close_locals(0);
            self.bytecode.emit_abc(LuauOpcode::LOP_RETURN, 0, 1, 0);
        }

        if self.options.optimization_level >= 1 && self.options.debug_level >= 2 {
            self.gather_const_upvals(func_ref)?;
        }

        self.bytecode.set_debug_function_line_defined(
            (func_ref.location.begin.line as i32).saturating_add(1),
        );

        if self.options.debug_level >= 1 && !func_ref.debugname.is_empty() {
            self.bytecode
                .set_debug_function_name_bytes(self.names.as_bytes(func_ref.debugname));
        }

        if self.options.debug_level >= 2 {
            for &l in &self.upvals {
                let name = if l == self.exports.export_table_local_id {
                    Some(self.exports.export_table_local.name)
                } else {
                    self.arena.local(l).map(|local| local.name)
                };
                if let Some(name) = name {
                    self.bytecode
                        .push_debug_upval_bytes(self.names.as_bytes(name));
                }
            }
        }

        if self.options.type_info_level >= 1 {
            for &l in &self.upvals {
                let ty = self.local_types.find(&l).copied().unwrap_or(LBC_TYPE_ANY);
                self.bytecode.push_upval_type_info(ty);
            }
        }

        if self.options.optimization_level >= 1 {
            self.bytecode.fold_jumps();
        }
        self.bytecode.expand_jumps();
        self.pop_locals(0);

        if self.bytecode.get_instruction_count() > 1000000 {
            return Err(self.abort_compile(
                func_ref.location,
                format_args!(
                    "Exceeded function instruction limit; split the function into parts to compile"
                ),
            ));
        }

        if let Some(func_type) = self.function_types.find(&func_id) {
            self.bytecode.set_function_type_info(func_type.clone());
        }

        if func_ref.function_depth == 0 && !self.has_loops {
            *protoflags |= 2; // LPF_NATIVE_COLD = 1 << 1 (was wrongly 1)
        }
        if func_ref.has_native_attribute(self.arena) {
            *protoflags |= 4; // LPF_NATIVE_FUNCTION = 1 << 2 (was wrongly 2)
        }
        if nux_luau_common::FFlag::LuauExportValueSyntax.get()
            && !self.exports.is_empty()
            && func_ref.function_depth == 0
        {
            *protoflags |= LuauProtoFlag::LPF_USES_EXPORT as u8;
        }

        // C: `isInlinable = !hasMultiRet && !getfenvUsed && !setfenvUsed;
        //     if (FFlag::LuauEmitCallFeedback && isInlinable && upvals.empty()) flags |= LPF_INLINABLE;`
        // This whole block was missing, so the Rust compiler never marked functions inlinable.
        let is_inlinable = !self.has_multi_ret && !self.getfenv_used && !self.setfenv_used;
        let mut cost_model = 0;
        if nux_luau_common::FFlag::LuauEmitCallFeedback.get()
            && is_inlinable
            && self.upvals.is_empty()
        {
            *protoflags |= 8; // LPF_INLINABLE = 1 << 3
            cost_model = model_cost_ast_node_ast_local_usize_dense_hash_map_ast_expr_call_i32_dense_hash_map_ast_expr_constant(
                self.arena,
                func_ref.body,
                func_args,
                &self.builtins,
                &self.constants,
            );
        }

        self.bytecode.end_function(
            self.stack_size as u8,
            self.upvals.len() as u8,
            *protoflags,
            cost_model,
        );

        if let Some(f) = self.functions.get_or_insert(func_id) {
            f.id = fid;
            f.upvals = self.upvals.clone();
        }

        if self.options.optimization_level >= 2
            && !func_ref.vararg
            && func_ref.self_.is_none()
            && !self.getfenv_used
            && !self.setfenv_used
        {
            let cost_model = if cost_model == 0 {
                model_cost_ast_node_ast_local_usize_dense_hash_map_ast_expr_call_i32_dense_hash_map_ast_expr_constant(
                    self.arena,
                    func_ref.body,
                    func_args,
                    &self.builtins,
                    &self.constants,
                )
            } else {
                cost_model
            };
            let returns_one = if self.always_terminates_block(func_ref.body) {
                let arena = self.arena;
                let mut rv = self.return_visitor_return_visitor();
                nux_luau_ast::visit::ast_stat_block_visit(arena, func_ref.body, &mut rv);
                Some(rv.returns_one)
            } else {
                None
            };

            if let Some(f) = self.functions.get_or_insert(func_id) {
                // C++: `f.canInline = !(DebugLuauNoInline && func->hasAttribute(DebugNoinline))`.
                f.can_inline = !nux_luau_common::FFlag::DebugLuauNoInline.get()
                    || func_ref
                        .get_attribute(
                            self.arena,
                            nux_luau_ast::records::ast_attr::AstAttrType::DebugNoinline,
                        )
                        .is_none();
                f.stack_size = self.stack_size;
                f.cost_model = cost_model;
                if let Some(returns_one) = returns_one {
                    f.returns_one = returns_one;
                }
            }
        }

        self.upvals.clear();
        self.stack_size = 0;
        self.arg_count = 0;
        self.has_loops = false;
        self.has_multi_ret = false;
        self.current_function = FuncId::NONE;
        self.current_function_depth = 0;
        self.current_function_location = Location::default();
        self.reg_top = saved_reg_top;
        Ok(fid)
    }
}
