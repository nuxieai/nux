use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
use crate::records::bc_block_edge::BcBlockEdge;
use crate::records::bc_op::BcOp;
use crate::records::sccp::Sccp;
use crate::type_aliases::bc_edges::BcEdges;

impl<'func, 'ops> Sccp<'func, 'ops> {
    pub fn remove_dead_edges(&mut self, inst_op: BcOp) {
        let targets = self.jump_targets(inst_op);
        let Some(block_op) = self
            .func()
            .instructions
            .get(inst_op.index as usize)
            .map(|inst| inst.block)
        else {
            return;
        };
        let mut live_target = None;
        for target in targets {
            if target.dead {
                let filtered: Option<BcEdges> =
                    self.func().blocks.get(block_op.index as usize).map(|b| {
                        b.successors
                            .iter()
                            .copied()
                            .filter(|edge| edge.target != target.block_op)
                            .collect()
                    });
                if let (Some(filtered), Some(block)) = (
                    filtered,
                    self.func_mut().blocks.get_mut(block_op.index as usize),
                ) {
                    block.successors = filtered;
                }
            } else {
                live_target = Some(target.block_op);
            }
        }
        let Some(live_target) = live_target else {
            return;
        };
        let Some(block) = self.func_mut().blocks.get_mut(block_op.index as usize) else {
            return;
        };
        if let Some(edge) = block
            .successors
            .iter_mut()
            .find(|edge| edge.target == live_target)
        {
            edge.kind = BcBlockEdgeKind::Fallthrough;
        } else {
            block.successors.push(BcBlockEdge {
                kind: BcBlockEdgeKind::Fallthrough,
                target: live_target,
            });
        }
    }
}
