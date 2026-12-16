use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;

pub fn uses_of(function: &BcFunction, def: BcOp) -> &[BcOp] {
    if def.kind == BcOpKind::Inst {
        function
            .instructions
            .get(def.index as usize)
            .map_or(&[], |inst| inst.uses.as_slice())
    } else if def.kind == BcOpKind::Phi {
        function
            .phis
            .get(def.index as usize)
            .map_or(&[], |phi| phi.uses.as_slice())
    } else {
        &[]
    }
}
