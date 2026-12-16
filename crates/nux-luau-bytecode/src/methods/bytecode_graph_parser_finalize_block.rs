use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;

impl BytecodeGraphParser<'_> {
    pub fn finalize_block(&mut self, block: BcOp) {
        let Some(successors) = self
            .func
            .blocks
            .get(block.index as usize)
            .map(|b| b.successors.clone())
        else {
            return;
        };
        for successor in &successors {
            let successor_index = successor.target.index as usize;
            let should_seal = if let Some(prod) = self.producers.get_mut(successor_index) {
                if prod.unsealed_preds > 0 {
                    prod.unsealed_preds = prod.unsealed_preds.saturating_sub(1);
                    prod.unsealed_preds == 0
                } else {
                    false
                }
            } else {
                false
            };
            if should_seal {
                self.seal_block(successor.target);
            }
        }
    }
}
