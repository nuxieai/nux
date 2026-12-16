use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_block_edge::BcBlockEdge;
use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;

impl<'a> BytecodeGraphParser<'a> {
    pub fn add_successor(&mut self, from_op: BcOp, to_op: BcOp, kind: BcBlockEdgeKind) -> bool {
        if from_op.kind != BcOpKind::Block
            || to_op.kind != BcOpKind::Block
            || (from_op.index as usize) >= self.func.blocks.len()
            || (to_op.index as usize) >= self.func.blocks.len()
        {
            return false;
        }

        if let Some(from) = self.func.block_op(from_op) {
            from.successors.push_back(BcBlockEdge {
                kind,
                target: to_op,
            });
        }

        if let Some(to) = self.func.block_op(to_op) {
            to.predecessors.push_back(BcBlockEdge {
                kind,
                target: from_op,
            });
        }

        true
    }
}
