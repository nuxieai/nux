use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;

#[derive(Debug)]
pub struct BcInstHelper<'a> {
    pub(crate) graph: &'a mut BcFunction,
    pub(crate) op: BcOp,
}

impl<'a> BcInstHelper<'a> {
    pub(crate) fn new(graph: &'a mut BcFunction, op: BcOp) -> Self {
        Self { graph, op }
    }

    pub fn detach(&mut self) {
        let block = self.operator_deref().block;
        if block.kind != crate::enums::bc_op_kind::BcOpKind::Block {
            return;
        }
        let op = self.op;
        if let Some(blk) = self.graph.blocks.get_mut(block.index as usize) {
            blk.ops.retain(|candidate| *candidate != op);
        }
        self.operator_deref_mut().block = BcOp::default();
    }
}
