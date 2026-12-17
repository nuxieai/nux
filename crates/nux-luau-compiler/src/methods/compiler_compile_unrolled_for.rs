use crate::enums::type_compiler::Type as LoopJumpType;
use crate::enums::type_constant_folding::Type;
use crate::functions::fold_constants::fold_constants;
use crate::functions::undo_changes_constant_folding::undo_changes_dense_hash_map_ast_expr_constant_expr_constant_change_log;
use crate::functions::undo_changes_constant_folding_alt_b::undo_changes_dense_hash_map_ast_local_constant_local_constant_change_log;
use crate::records::compiler::Compiler;
use crate::records::constant::{Constant, ConstantData};
use crate::records::loop_jump::LoopJump;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat::AstStat;
use nux_luau_ast::records::ast_stat_for::AstStatFor;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_unrolled_for(
        &mut self,
        stat: *mut AstStatFor,
        trip_count: i32,
        from: f64,
        step: f64,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        unsafe {
            let stat_ref = &*stat;
            let old_locals = self.local_stack.len();
            let old_jumps = self.loop_jumps.len();

            self.loops.push(crate::records::r#loop::Loop {
                local_offset: old_locals,
                local_offset_continue: old_locals,
                continue_used: core::ptr::null_mut(),
            });

            self.expr_changes.clear();
            self.local_changes.clear();

            for iv in 0..trip_count {
                self.locstants.set(
                    stat_ref.var,
                    Constant {
                        r#type: Type::Type_Number,
                        data: ConstantData::Number(from + f64::from(iv) * step),
                    },
                );

                fold_constants(
                    self.arena,
                    &mut self.constants,
                    &mut self.variables,
                    &mut self.locstants,
                    &mut self.const_strings,
                    self.builtins_fold.then_some(&self.builtins),
                    &self.builtins_fold_library_k,
                    self.options.vector_precision == 1,
                    self.options.library_member_constant_cb,
                    stat as *mut AstNode,
                    self.names,
                    &self.table_constants,
                    if iv == 0 {
                        Some(&mut self.expr_changes)
                    } else {
                        None
                    },
                    if iv == 0 {
                        Some(&mut self.local_changes)
                    } else {
                        None
                    },
                )
                .map_err(|e| self.abort_with_error(e))?;

                let iter_jumps = self.loop_jumps.len();
                self.compile_stat(stat_ref.body as *mut AstStat)?;

                let cont_label = self.bytecode.emit_label();

                let cont_labels: Vec<usize> = self
                    .loop_jumps
                    .get(iter_jumps..)
                    .unwrap_or(&[])
                    .iter()
                    .filter(|j| j.r#type == LoopJumpType::Continue)
                    .map(|j| j.label)
                    .collect();
                for label in cont_labels {
                    self.patch_jump(stat as *mut AstNode, label, cont_label)?;
                }
            }

            let end_label = self.bytecode.emit_label();

            let break_labels: Vec<usize> = self
                .loop_jumps
                .get(old_jumps..)
                .unwrap_or(&[])
                .iter()
                .filter(|j| j.r#type == LoopJumpType::Break)
                .map(|j| j.label)
                .collect();
            for label in break_labels {
                self.patch_jump(stat as *mut AstNode, label, end_label)?;
            }

            self.loop_jumps.resize(
                old_jumps,
                LoopJump {
                    r#type: LoopJumpType::Break,
                    label: 0,
                },
            );

            self.loops.pop();

            if let Some(slot) = self.locstants.get_or_insert(stat_ref.var) {
                slot.r#type = Type::Type_Unknown;
            }

            undo_changes_dense_hash_map_ast_expr_constant_expr_constant_change_log(
                &mut self.constants,
                &self.expr_changes,
            );
            undo_changes_dense_hash_map_ast_local_constant_local_constant_change_log(
                &mut self.locstants,
                &self.local_changes,
            );
        }

        Ok(())
    }
}
