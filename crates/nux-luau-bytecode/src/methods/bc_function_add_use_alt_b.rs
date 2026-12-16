use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;

impl BcFunction {
    pub fn add_use_phi(&mut self, phi_user: BcOp, used_op: BcOp) {
        if !self.has_valid_producer(used_op) {
            return;
        }
        let Some(phi) = self.phi_op(phi_user) else {
            return;
        };
        phi.ops.push_back(used_op);
        self.record_use(used_op, phi_user);
    }
}
