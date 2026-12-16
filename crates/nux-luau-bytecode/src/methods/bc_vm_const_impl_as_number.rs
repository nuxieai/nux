use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const_impl::BcVmConstImpl;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BcVmConstImpl {
    pub fn as_number(&self, func: &BcFunction, vm_const_op: &BcOp) -> f64 {
        let Some(vm_const) = func.const_op_ref(*vm_const_op) else {
            return 0.0;
        };
        LUAU_ASSERT!(vm_const.kind == BcVmConstKind::Number);
        vm_const.value.as_number()
    }
}
