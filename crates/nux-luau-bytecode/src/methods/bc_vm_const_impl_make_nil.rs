use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::functions::find_or_add_const::find_or_add_const;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const::BcVmConst;
use crate::records::bc_vm_const_impl::BcVmConstImpl;

impl BcVmConstImpl {
    pub fn make_nil(&self, func: &mut BcFunction) -> BcOp {
        let mut result = BcVmConst::new();
        result.kind = BcVmConstKind::Nil;
        find_or_add_const(func, &result)
    }
}
