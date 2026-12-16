use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;
use crate::type_aliases::reg::Reg;

impl BytecodeGraphParser<'_> {
    pub fn read_variable(&mut self, block: BcOp, reg: Reg) -> Option<BcOp> {
        let block_index = block.index as usize;
        let producer = self.producers.get(block_index)?;

        if reg as i32 > producer.invalidAfter {
            return None;
        }
        if let Some(local) = producer.own.get(&reg) {
            return Some(*local);
        }
        if let Some(cached) = producer.cached.get(&reg) {
            return Some(*cached);
        }

        let multi_return = producer.multiReturn;
        let multi_return_start = producer.multiReturnStart;
        if multi_return.kind != BcOpKind::None && reg >= multi_return_start {
            let projection = self
                .func
                .add_proj(multi_return, reg.saturating_sub(multi_return_start) as u32);
            if let Some(producer) = self.producers.get_mut(block_index) {
                producer.cached.insert(reg, projection);
            }
            return Some(projection);
        }

        Some(self.read_variable_recursive(block, reg))
    }
}
