use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const_impl::BcVmConstImpl;

impl BcVmConstImpl {
    pub fn is_arithmetic_constant(&self, func: &BcFunction, vm_const_op: &BcOp) -> bool {
        func.const_op_ref(*vm_const_op)
            .is_some_and(|c| c.kind == BcVmConstKind::Number)
    }
}
