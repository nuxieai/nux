use crate::records::bc_function::VmConst;
use crate::records::bc_get_var_args::BcGetVarArgs;
use crate::records::bc_load_nil::BcLoadNil;
use crate::records::bc_move::BcMove;
use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;
use crate::type_aliases::reg::Reg;

impl<'a> CallInliner<'a> {
    pub fn replace_get_var_arg(&mut self, caller_block_op: BcOp, target_get_var_args_op: BcOp) {
        let (raw_count, start_reg) = {
            let mut get_var_args =
                BcGetVarArgs::<VmConst>::from(self.target, target_get_var_args_op);
            (get_var_args.values_count(), get_var_args.start_reg())
        };
        let Some(raw_count) = raw_count else {
            return;
        };
        let numparams = self.target.numparams as usize;
        let count = if raw_count < 0 {
            self.call_params.len().saturating_sub(numparams)
        } else {
            raw_count as usize
        };

        let mut moves = Vec::new();
        for i in 0..count {
            let target_reg = (start_reg as u32).wrapping_add(i as u32);
            let caller_reg = self.map_to_caller_reg(target_reg as Reg);

            if let Some(&src_op) = self.call_params.get(numparams.saturating_add(i)) {
                let mut move_op = BcMove::<VmConst>::create(self.caller);
                move_op.set_src(src_op);
                move_op.set_out_reg(caller_reg);
                move_op.append_to(caller_block_op);
                moves.push(move_op.op());
            } else {
                let mut load_nil = BcLoadNil::<VmConst>::create(self.caller);
                load_nil.set_out_reg(caller_reg);
                load_nil.append_to(caller_block_op);
                moves.push(load_nil.op());
            }
        }

        self.var_arg_moves.try_insert(target_get_var_args_op, moves);
    }
}
