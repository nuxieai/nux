use crate::records::bc_op::BcOp;
use crate::records::constness_lattice::ConstnessLattice;
use crate::records::sccp::Sccp;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'func, 'ops> Sccp<'func, 'ops> {
    pub fn visit_phi(&mut self, phi_op: BcOp) {
        let Some((ops, uses)) = self.func().phis.get(phi_op.index as usize).map(|phi| {
            LUAU_ASSERT!(!phi.ops.is_empty());
            (phi.ops.clone(), phi.uses.clone())
        }) else {
            return;
        };
        let mut fold = ConstnessLattice::default();
        for op in ops.iter() {
            let lattice = self.state.operand_lattice(op);
            fold = lattice.merge(&fold);
        }
        let previous = self
            .state
            .op_constness
            .get_or_insert(phi_op)
            .copied()
            .unwrap_or_default();
        if fold != previous {
            self.ssa_worklist.extend(uses);
        }
        self.state.op_constness.set(phi_op, fold);
    }
}
