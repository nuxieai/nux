use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
use crate::records::bc_block_edge::BcBlockEdge;
use crate::records::bc_cmp_proto::BcCmpProto;
use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;

impl<'a> CallInliner<'a> {
    pub fn append_cmp_proto(&mut self, prev_block_op: BcOp, target_op: BcOp, target_proto_id: u32) {
        let call_block = self
            .caller
            .instructions
            .get(self.call_op.index as usize)
            .map(|inst| inst.block)
            .unwrap_or_default();
        {
            let mut cmp_proto =
                BcCmpProto::<crate::records::bc_function::VmConst>::create(self.caller);
            cmp_proto.set_closure(target_op);
            cmp_proto.set_proto_id(target_proto_id);
            cmp_proto.set_fallback(call_block);
            cmp_proto.append_to(prev_block_op);
        }
        if let Some(prev_blk) = self.caller.blocks.get_mut(prev_block_op.index as usize) {
            prev_blk.successors.push_back(BcBlockEdge {
                kind: BcBlockEdgeKind::Branch,
                target: call_block,
            });
        }
        if let Some(call_blk) = self.caller.blocks.get_mut(call_block.index as usize) {
            call_blk.predecessors.push_back(BcBlockEdge {
                kind: BcBlockEdgeKind::Branch,
                target: prev_block_op,
            });
        }
    }
}
