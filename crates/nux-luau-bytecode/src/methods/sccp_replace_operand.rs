use crate::records::bc_op::BcOp;
use crate::records::sccp::Sccp;

impl<'func, 'ops> Sccp<'func, 'ops> {
    pub fn replace_operand(&mut self, inst_op: BcOp, old_op: BcOp, new_op: BcOp) {
        if let Some(inst) = self.func_mut().instructions.get_mut(inst_op.index as usize) {
            for operand in inst.ops.iter_mut() {
                if *operand == old_op {
                    *operand = new_op;
                }
            }
        }
    }
}
