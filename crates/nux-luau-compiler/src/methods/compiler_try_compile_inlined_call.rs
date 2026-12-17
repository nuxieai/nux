use crate::functions::compute_cost::compute_cost;
use crate::functions::unwrap_expr_of_type::unwrap_expr_function;
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::FuncId;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::location::Location;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    #[allow(clippy::too_many_arguments)]
    pub fn try_compile_inlined_call(
        &mut self,
        call_location: Location,
        expr_ref: &AstExprCall,
        func_id: FuncId,
        target: u8,
        target_count: u8,
        mult_ret: bool,
        threshold_base: i32,
        threshold_max_boost: i32,
        depth_limit: i32,
    ) -> Result<bool, crate::records::compiler::CompileAbort> {
        let Some(fi) = self.functions.find(&func_id) else {
            LUAU_ASSERT!(false, "function missing from functions map");
            return Ok(false);
        };
        let Some(&func_ref) = self.arena.func(func_id) else {
            LUAU_ASSERT!(false, "function missing from arena");
            return Ok(false);
        };
        let fi_stack_size = fi.stack_size;
        let mut call_cost_model = fi.cost_model;
        let fi_cost_model = fi.cost_model;

        if self.reg_top > 128 || fi_stack_size > 32 {
            self.bytecode
                .add_debug_remark(format_args!("inlining failed: high register pressure"));
            return Ok(false);
        }

        if self.inline_frames.len() as i32 >= depth_limit {
            self.bytecode
                .add_debug_remark(format_args!("inlining failed: too many inlined frames"));
            return Ok(false);
        }

        for frame in &self.inline_frames {
            if frame.func == func_id {
                self.bytecode.add_debug_remark(format_args!(
                    "inlining failed: can't inline recursive calls"
                ));
                return Ok(false);
            }
        }

        if mult_ret {
            self.bytecode.add_debug_remark(format_args!(
                "inlining failed: can't convert fixed returns to multret"
            ));
            return Ok(false);
        }

        let func_args = self.arena.locals(func_ref.args);
        let expr_args = self.arena.exprs(expr_ref.args);
        let expr_func = expr_ref.func;

        let mut varc = [false; 8];
        let mut has_constant = false;

        let shared_len = func_args.len().min(expr_args.len()).min(varc.len());
        for (slot, &arg) in varc.iter_mut().zip(expr_args.iter()).take(shared_len) {
            if self.is_constant(arg) {
                *slot = true;
                has_constant = true;
            }
        }

        if expr_args
            .last()
            .is_some_and(|&last| !self.is_expr_mult_ret(last))
        {
            let start = expr_args.len();
            let end = func_args.len().min(varc.len());
            if let Some(tail) = varc.get_mut(start..end) {
                for slot in tail {
                    *slot = true;
                    has_constant = true;
                }
            }
        }

        if has_constant {
            call_cost_model = self.cost_model_inlined_call(expr_ref, &func_ref)?;
        }

        let inlined_cost = compute_cost(
            call_cost_model,
            varc.get(..core::cmp::min(func_args.len(), 8))
                .unwrap_or(&[]),
        );
        let baseline_cost = compute_cost(fi_cost_model, &[]).saturating_add(3);
        let inline_profit = if inlined_cost == 0 {
            threshold_max_boost
        } else {
            let scaled = baseline_cost.saturating_mul(100);
            core::cmp::min(
                threshold_max_boost,
                scaled
                    .checked_div(inlined_cost)
                    .unwrap_or(threshold_max_boost),
            )
        };

        let threshold = threshold_base.saturating_mul(inline_profit) / 100;

        if nux_luau_common::FFlag::LuauCompileIifeInline.get() {
            let is_iife = unwrap_expr_function(self.arena, expr_func).is_some();

            if inlined_cost > threshold && !is_iife {
                self.bytecode.add_debug_remark(format_args!(
                    "inlining failed: too expensive (cost {}, profit {:.2}x)",
                    inlined_cost,
                    f64::from(inline_profit) / 100.0
                ));
                return Ok(false);
            }
        } else if inlined_cost > threshold {
            self.bytecode.add_debug_remark(format_args!(
                "inlining failed: too expensive (cost {}, profit {:.2}x)",
                inlined_cost,
                f64::from(inline_profit) / 100.0
            ));
            return Ok(false);
        }

        self.bytecode.add_debug_remark(format_args!(
            "inlining succeeded (cost {}, profit {:.2}x, depth {})",
            inlined_cost,
            f64::from(inline_profit) / 100.0,
            self.inline_frames.len() as i32
        ));

        self.compile_inlined_call(call_location, expr_ref, func_id, target, target_count)?;
        Ok(true)
    }
}
