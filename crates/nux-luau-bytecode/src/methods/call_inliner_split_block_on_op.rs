use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_block_edge::BcBlockEdge;
use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> CallInliner<'a> {
    pub fn split_block_on_op(&mut self, split_op: BcOp) -> (BcOp, BcOp) {
        let prev_block_op = self
            .caller
            .instructions
            .get(split_op.index as usize)
            .map(|inst| inst.block)
            .unwrap_or_default();
        LUAU_ASSERT!(prev_block_op.kind == BcOpKind::Block);
        let prev_idx = prev_block_op.index as usize;
        LUAU_ASSERT!(self
            .caller
            .blocks
            .get(prev_idx)
            .is_some_and(|b| b.ops.iter().any(|op| *op == split_op)));

        let insn_block_op = self.caller.add_block();
        let insn_idx = insn_block_op.index as usize;
        let (prev_sortkey, prev_chainkey) = self
            .caller
            .blocks
            .get(prev_idx)
            .map(|b| (b.sortkey, b.chainkey))
            .unwrap_or((0, 0));
        if let Some(blk) = self.caller.blocks.get_mut(insn_idx) {
            blk.sortkey = prev_sortkey;
            blk.chainkey = prev_chainkey.saturating_add(1);
        }

        let next_block_op = self.caller.add_block();
        let next_idx = next_block_op.index as usize;
        if let Some(blk) = self.caller.blocks.get_mut(next_idx) {
            blk.sortkey = prev_sortkey;
            blk.chainkey = prev_chainkey.saturating_add(2);
        }

        loop {
            let back_op = self
                .caller
                .blocks
                .get(prev_idx)
                .and_then(|b| b.ops.back().copied());
            let Some(back_op) = back_op else {
                break;
            };
            if back_op == split_op {
                break;
            }
            if let Some(blk) = self.caller.blocks.get_mut(prev_idx) {
                blk.ops.pop_back();
            }
            if let Some(blk) = self.caller.blocks.get_mut(next_idx) {
                blk.ops.push_front(back_op);
            }
            if let Some(inst) = self.caller.instructions.get_mut(back_op.index as usize) {
                inst.block = next_block_op;
            }
        }

        let prev_successors = self
            .caller
            .blocks
            .get(prev_idx)
            .map(|b| b.successors.clone())
            .unwrap_or_default();
        for e in &prev_successors {
            let succ = e.target;
            if let Some(succ_blk) = self.caller.blocks.get_mut(succ.index as usize) {
                for pred in succ_blk.predecessors.iter_mut() {
                    if pred.target == prev_block_op {
                        pred.target = next_block_op;
                    }
                }
            }
        }
        if let Some(next_blk) = self.caller.blocks.get_mut(next_idx) {
            next_blk.successors = prev_successors;
        }
        if let Some(prev_blk) = self.caller.blocks.get_mut(prev_idx) {
            prev_blk.successors.clear();
            prev_blk.successors.push_back(BcBlockEdge {
                kind: BcBlockEdgeKind::Fallthrough,
                target: insn_block_op,
            });
        }
        if let Some(insn_blk) = self.caller.blocks.get_mut(insn_idx) {
            insn_blk.predecessors.push_back(BcBlockEdge {
                kind: BcBlockEdgeKind::Fallthrough,
                target: prev_block_op,
            });
            insn_blk.successors.push_back(BcBlockEdge {
                kind: BcBlockEdgeKind::Fallthrough,
                target: next_block_op,
            });
        }
        if let Some(next_blk) = self.caller.blocks.get_mut(next_idx) {
            next_blk.predecessors.push_back(BcBlockEdge {
                kind: BcBlockEdgeKind::Fallthrough,
                target: insn_block_op,
            });
        }

        LUAU_ASSERT!(
            self.caller
                .blocks
                .get(prev_idx)
                .and_then(|b| b.ops.back().copied())
                == Some(split_op)
        );
        if let Some(prev_blk) = self.caller.blocks.get_mut(prev_idx) {
            prev_blk.ops.pop_back();
        }
        if let Some(insn_blk) = self.caller.blocks.get_mut(insn_idx) {
            insn_blk.ops.push_back(split_op);
        }
        if let Some(inst) = self.caller.instructions.get_mut(split_op.index as usize) {
            inst.block = insn_block_op;
        }

        (prev_block_op, next_block_op)
    }
}
