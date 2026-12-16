use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const_impl::BcVmConstImpl;

impl BcVmConstImpl {
    pub fn kind_equals(&self, func: &BcFunction, lhs_op: &BcOp, rhs_op: &BcOp) -> Option<bool> {
        let lhs = func.const_op_ref(*lhs_op)?;
        let rhs = func.const_op_ref(*rhs_op)?;
        Some(lhs.kind == rhs.kind)
    }
}
