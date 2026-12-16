use crate::records::bc_op::BcOp;
use crate::records::block_producers::BlockProducers;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;
use crate::type_aliases::reg::Reg;

impl<'a> BytecodeGraphParser<'a> {
    pub fn add_producer(&mut self, reg: Reg, op: BcOp) {
        if let Some(block_producers) = self.producers.get_mut(self.current_block.index as usize) {
            block_producers.own.insert(reg, op);
            block_producers.invalidAfter = core::cmp::max(reg as i32, block_producers.invalidAfter);
        }
        self.func.regs.insert(op, reg);
    }
}
