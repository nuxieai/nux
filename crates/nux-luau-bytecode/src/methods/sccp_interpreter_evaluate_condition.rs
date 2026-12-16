use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::condition_state::ConditionState;
use crate::enums::constness::Constness;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::sccp_interpreter::SccpInterpreter;
use crate::records::sccp_state::SccpState;

impl<'a> SccpInterpreter<'a> {
    pub fn evaluate_condition(
        &mut self,
        state: &mut SccpState,
        func: &BcFunction,
        op: BcOp,
    ) -> ConditionState {
        let lhs = state.operand_lattice(&op);
        if lhs.kind == Constness::VmConstant {
            let Some(vm_const) = lhs.vm_const else {
                return ConditionState::Unknown;
            };
            match self.impl_.falsey(func, &vm_const) {
                Some(true) => ConditionState::AlwaysFalse,
                Some(false) => ConditionState::AlwaysTrue,
                None => ConditionState::Unknown,
            }
        } else if lhs.kind == Constness::ImmConstant {
            let Some(imm) = lhs.imm_const else {
                return ConditionState::Unknown;
            };
            if imm.kind == BcImmKind::Boolean {
                if imm.value.as_bool() {
                    ConditionState::AlwaysTrue
                } else {
                    ConditionState::AlwaysFalse
                }
            } else {
                ConditionState::Unknown
            }
        } else {
            ConditionState::Unknown
        }
    }
}
