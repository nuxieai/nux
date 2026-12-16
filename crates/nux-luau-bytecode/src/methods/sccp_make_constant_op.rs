use crate::enums::constness::Constness;
use crate::records::bc_op::BcOp;
use crate::records::constness_lattice::ConstnessLattice;
use crate::records::sccp::Sccp;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'func, 'ops> Sccp<'func, 'ops> {
    pub fn make_constant_op(&mut self, lattice: ConstnessLattice) -> BcOp {
        if lattice.kind == Constness::VmConstant {
            let Some(vm_const) = lattice.vm_const else {
                LUAU_ASSERT!(false, "missing VM constant in lattice");
                return BcOp::new();
            };
            let Some(value) = self.func().constants.get(vm_const.index as usize).cloned() else {
                return BcOp::new();
            };
            self.func_mut().add_const(&value)
        } else if lattice.kind == Constness::ImmConstant {
            let Some(imm) = lattice.imm_const else {
                LUAU_ASSERT!(false, "missing immediate constant in lattice");
                return BcOp::new();
            };
            self.func_mut().add_imm_value(&imm)
        } else {
            LUAU_ASSERT!(false, "makeConstantOp called on non-constant lattice value");
            BcOp::new()
        }
    }
}
