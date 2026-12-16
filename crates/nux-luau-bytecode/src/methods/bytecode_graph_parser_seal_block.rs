use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;

impl BytecodeGraphParser<'_> {
    pub fn seal_block(&mut self, block: BcOp) {
        let block_index = block.index as usize;
        let Some(prod) = self.producers.get_mut(block_index) else {
            return;
        };
        if prod.sealed {
            return;
        }

        prod.sealed = true;
        let pending = core::mem::take(&mut prod.incomplete_phis);
        for (reg, phi_op) in pending {
            let value = self.add_phi_operands(reg, phi_op, block);
            if let Some(prod) = self.producers.get_mut(block_index) {
                if prod.cached.get(&reg) == Some(&phi_op) {
                    prod.cached.insert(reg, value);
                }
            }
        }
    }
}
