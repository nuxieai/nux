use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;
use crate::type_aliases::reg::Reg;

impl BytecodeGraphParser<'_> {
    pub fn read_variable_recursive(&mut self, block: BcOp, reg: Reg) -> BcOp {
        let block_index = block.index as usize;
        let undefined = BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, reg as u32);

        if self.producers.get(block_index).is_some_and(|p| !p.sealed) {
            let phi_op = self.make_phi(block, reg);
            if let Some(prod) = self.producers.get_mut(block_index) {
                prod.incomplete_phis.insert(reg, phi_op);
                prod.cached.insert(reg, phi_op);
            }
            return phi_op;
        }

        let Some(predecessors) = self
            .func
            .blocks
            .get(block_index)
            .map(|b| b.predecessors.clone())
        else {
            return undefined;
        };

        if predecessors.is_empty() {
            return undefined;
        }

        if let [only_pred] = predecessors.as_slice() {
            if let Some(prod) = self.producers.get_mut(block_index) {
                prod.cached.insert(reg, undefined);
            }
            let value = self
                .read_variable(only_pred.target, reg)
                .unwrap_or(undefined);
            if let Some(prod) = self.producers.get_mut(block_index) {
                prod.cached.insert(reg, value);
            }
            return value;
        }

        let phi_op = self.make_phi(block, reg);
        if let Some(prod) = self.producers.get_mut(block_index) {
            prod.cached.insert(reg, phi_op);
        }
        let value = self.add_phi_operands(reg, phi_op, block);
        if let Some(prod) = self.producers.get_mut(block_index) {
            prod.cached.insert(reg, value);
        }
        value
    }
}
