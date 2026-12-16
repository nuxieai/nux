use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;

impl BcFunction {
    pub fn set_ops(&mut self, op: BcOp, new_ops: &[BcOp]) {
        let Some(old_ops) = self
            .instructions
            .get(op.index as usize)
            .map(|inst| inst.ops.clone())
        else {
            return;
        };
        for old_op in old_ops.iter().copied() {
            self.erase_use(op, old_op);
        }

        if let Some(inst) = self.instructions.get_mut(op.index as usize) {
            inst.ops.clear();
            for &new_op in new_ops {
                inst.ops.push(new_op);
            }
        }
        for &new_op in new_ops {
            self.record_use(new_op, op);
        }
    }
}
