use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const_impl::BcVmConstImpl;

impl BcVmConstImpl {
    pub fn is_orderable(&self, func: &BcFunction, vm_const_op: &BcOp) -> bool {
        let Some(vm_const) = func.const_op_ref(*vm_const_op) else {
            return false;
        };
        matches!(
            vm_const.kind,
            BcVmConstKind::Number | BcVmConstKind::Integer | BcVmConstKind::String
        )
    }
}
