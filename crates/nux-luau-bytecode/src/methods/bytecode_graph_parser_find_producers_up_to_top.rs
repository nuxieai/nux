use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;
use crate::type_aliases::reg::Reg;

use alloc::vec::Vec;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> BytecodeGraphParser<'a> {
    pub fn find_producers_up_to_top(&mut self, block: BcOp, reg: Reg) -> Vec<BcOp> {
        // We assume it called only for search of var return calls.
        LUAU_ASSERT!(block.index < self.producers.len() as u32);

        let Some(block_producers) = self.producers.get(block.index as usize) else {
            return Vec::new();
        };
        LUAU_ASSERT!(block_producers.multiReturn.kind == crate::enums::bc_op_kind::BcOpKind::Inst);
        let multi_return_start = block_producers.multiReturnStart;
        let multi_return = block_producers.multiReturn;

        // So we need to find all producers from reg to blockProducers.multiReturnStart.
        let cap = (multi_return_start as usize)
            .saturating_sub(reg as usize)
            .saturating_add(1);
        let mut res = Vec::with_capacity(cap);

        for r in reg..multi_return_start {
            let static_reg_op = self.read_variable(block, r);
            LUAU_ASSERT!(static_reg_op.is_some());
            if let Some(op) = static_reg_op {
                res.push(op);
            }
        }

        res.push(multi_return);

        // multireturn is consumed, clean it up
        if let Some(block_producers) = self.producers.get_mut(block.index as usize) {
            block_producers.multiReturn = BcOp::new();
            block_producers.multiReturnStart = 0xFF;
        }

        res
    }
}
