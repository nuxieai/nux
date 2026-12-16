use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
use crate::records::bc_block_edge::BcBlockEdge;
use crate::records::bc_call_fb::BcCallFB;
use crate::records::bc_function::VmConst;
use crate::records::bc_load_nil::BcLoadNil;
use crate::records::bc_move::BcMove;
use crate::records::bc_op::BcOp;
use crate::records::bc_return::BcReturn;
use crate::records::call_inliner::CallInliner;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> CallInliner<'a> {
    pub fn replace_return(
        &mut self,
        next_block_op: BcOp,
        caller_block_op: BcOp,
        target_return_op: BcOp,
    ) -> bool {
        let (return_count, values) = {
            let mut ret = BcReturn::<VmConst>::from(self.target, target_return_op);
            (ret.return_count(), ret.values())
        };
        let Some(return_count) = return_count else {
            return false;
        };
        if return_count < 0 {
            return false;
        }

        let mut i: u32 = 0;
        for &val_op in &values {
            let src = self.map_to_caller_op(val_op);
            let op = {
                let mut move_op = BcMove::<VmConst>::create(self.caller);
                move_op.set_src(src);
                move_op.set_out_reg(self.target_reg.wrapping_add(i as u8));
                move_op.append_to(caller_block_op);
                move_op.op()
            };
            self.set_return_op(i, op);
            i = i.saturating_add(1);
        }

        let Some(call_res) = ({
            let mut call = BcCallFB::<VmConst>::from(self.caller, self.call_op);
            call.return_count()
        }) else {
            return false;
        };
        if call_res < 0 {
            return false;
        }
        let call_res = call_res as u32;

        while i < call_res {
            let op = {
                let mut load_nil = BcLoadNil::<VmConst>::create(self.caller);
                load_nil.set_out_reg(self.target_reg.wrapping_add(i as u8));
                load_nil.append_to(caller_block_op);
                load_nil.op()
            };
            self.set_return_op(i, op);
            i = i.saturating_add(1);
        }

        if let Some(caller_block) = self.caller.blocks.get_mut(caller_block_op.index as usize) {
            caller_block.successors.push_back(BcBlockEdge {
                kind: BcBlockEdgeKind::Fallthrough,
                target: next_block_op,
            });
        }
        if let Some(next_block) = self.caller.blocks.get_mut(next_block_op.index as usize) {
            next_block.predecessors.push_back(BcBlockEdge {
                kind: BcBlockEdgeKind::Fallthrough,
                target: caller_block_op,
            });
        }

        true
    }
}
