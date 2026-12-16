use crate::enums::bc_block_flag::BcBlockFlag;
use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_block::BcBlock;
use crate::records::bc_block_edge::BcBlockEdge;
use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a> CallInliner<'a> {
    pub fn migrate_blocks(&mut self, next_block_op: BcOp) -> bool {
        let call_block = self
            .caller
            .instructions
            .get(self.call_op.index as usize)
            .map(|inst| inst.block)
            .unwrap_or_default();
        let (insn_block_sort_key, insn_block_chain_key) = self
            .caller
            .blocks
            .get(call_block.index as usize)
            .map(|b| (b.sortkey, b.chainkey))
            .unwrap_or((0, 0));
        let mut max_chain_key = 0u32;

        let target_blocks_len = self.target.blocks.len();
        for i in 0..target_blocks_len {
            let Some(target_blk) = self.target.blocks.get(i) else {
                break;
            };
            let target_block_sortkey = target_blk.sortkey;
            let target_block_ops: Vec<BcOp> = target_blk.ops.iter().copied().collect();
            let target_successors = target_blk.successors.clone();
            let target_predecessors = target_blk.predecessors.clone();

            let caller_block_id = self
                .caller_blocks_size_before_inline
                .saturating_add(i as u32);
            let caller_block_idx = caller_block_id as usize;
            let caller_block_op = BcOp::bc_op_bc_op_kind_u32(BcOpKind::Block, caller_block_id);

            if i as u32 == self.target.exit_block.index {
                if let Some(caller_block) = self.caller.blocks.get_mut(caller_block_idx) {
                    caller_block.sortkey = BcBlock::K_BLOCK_NO_START_PC;
                    caller_block.flags |= BcBlockFlag::Dead as u8;
                }
                continue;
            }

            if let Some(caller_block) = self.caller.blocks.get_mut(caller_block_idx) {
                caller_block.sortkey = insn_block_sort_key;
                caller_block.chainkey = insn_block_chain_key.saturating_add(target_block_sortkey);
                max_chain_key = core::cmp::max(caller_block.chainkey, max_chain_key);
            }

            for e in &target_successors {
                if e.target != self.target.exit_block {
                    let mapped_target = self.map_block_op(e.target);
                    if let Some(caller_block) = self.caller.blocks.get_mut(caller_block_idx) {
                        caller_block.successors.push_back(BcBlockEdge {
                            kind: e.kind,
                            target: mapped_target,
                        });
                    }
                }
            }

            for e in &target_predecessors {
                let mapped_target = self.map_block_op(e.target);
                if let Some(caller_block) = self.caller.blocks.get_mut(caller_block_idx) {
                    caller_block.predecessors.push_back(BcBlockEdge {
                        kind: e.kind,
                        target: mapped_target,
                    });
                }
            }

            for op in target_block_ops {
                let inst_op_code = self
                    .target
                    .instructions
                    .get(op.index as usize)
                    .map(|inst| inst.op)
                    .unwrap_or(LuauOpcode::LOP_NOP);
                if inst_op_code == LuauOpcode::LOP_GETVARARGS {
                    self.replace_get_var_arg(caller_block_op, op);
                } else if inst_op_code == LuauOpcode::LOP_RETURN {
                    if !self.replace_return(next_block_op, caller_block_op, op) {
                        return false;
                    }
                } else if inst_op_code != LuauOpcode::LOP_PREPVARARGS {
                    let caller_inst_op = self.map_inst_op(op);
                    if let Some(caller_block) = self.caller.blocks.get_mut(caller_block_idx) {
                        caller_block.append_instruction(caller_inst_op);
                    }
                    if let Some(inst) = self
                        .caller
                        .instructions
                        .get_mut(caller_inst_op.index as usize)
                    {
                        inst.block = caller_block_op;
                    }
                }
            }
        }

        if let Some(call_blk) = self.caller.blocks.get_mut(call_block.index as usize) {
            call_blk.chainkey = max_chain_key.saturating_add(1);
        }
        if let Some(next_blk) = self.caller.blocks.get_mut(next_block_op.index as usize) {
            next_blk.chainkey = max_chain_key.saturating_add(2);
        }

        true
    }

    pub fn migrate_block_phis(&mut self) {
        let target_blocks_len = self.target.blocks.len();
        for i in 0..target_blocks_len {
            let phis: Vec<BcOp> = self
                .target
                .blocks
                .get(i)
                .map(|b| b.phis.iter().copied().collect())
                .unwrap_or_default();
            let caller_idx = (self.caller_blocks_size_before_inline as usize).saturating_add(i);
            for phi_op in phis {
                let caller_phi_op = self.map_to_caller_op(phi_op);
                if let Some(blk) = self.caller.blocks.get_mut(caller_idx) {
                    blk.phis.push_back(caller_phi_op);
                }
            }
        }
    }
}
