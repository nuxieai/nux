use crate::records::bc_function::BcFunction;
use crate::records::bc_imm::BcImm;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const_impl::BcVmConstImpl;

impl BcVmConstImpl {
    pub fn as_imm(&self, func: &BcFunction, op: BcOp) -> BcImm {
        func.immediates
            .get(op.index as usize)
            .copied()
            .unwrap_or_default()
    }
}
