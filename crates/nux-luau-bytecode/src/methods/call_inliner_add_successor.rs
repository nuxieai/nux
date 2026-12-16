use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
use crate::records::bc_block_edge::BcBlockEdge;
use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> CallInliner<'a> {
    pub fn add_successor(&mut self, from_op: BcOp, to_op: BcOp, kind: BcBlockEdgeKind) {
        LUAU_ASSERT!(
            kind != BcBlockEdgeKind::Fallthrough
                || (self
                    .caller
                    .blocks
                    .get(from_op.index as usize)
                    .is_some_and(|b| !self.has_edge(&b.successors, BcBlockEdgeKind::Fallthrough))
                    && self.caller.blocks.get(to_op.index as usize).is_some_and(
                        |b| !self.has_edge(&b.predecessors, BcBlockEdgeKind::Fallthrough)
                    ))
        );

        if let Some(from) = self.caller.blocks.get_mut(from_op.index as usize) {
            from.successors.push_back(BcBlockEdge {
                kind,
                target: to_op,
            });
        }

        if let Some(to) = self.caller.blocks.get_mut(to_op.index as usize) {
            to.predecessors.push_back(BcBlockEdge {
                kind,
                target: from_op,
            });
        }
    }
}
