use crate::records::bc_function::BcFunction;
use crate::records::sccp::Sccp;
use crate::records::sccp_interpreter::SccpInterpreter;
use crate::records::sccp_state::SccpState;
use crate::records::vm_const_ops::VmConstOps;

impl<'func, 'ops> Sccp<'func, 'ops> {
    pub(crate) fn new(func: &'func mut BcFunction, impl_: &'ops dyn VmConstOps) -> Self {
        Self {
            func,
            impl_,
            state: SccpState::default(),
            interpreter: SccpInterpreter::new(impl_),
            block_uses: Default::default(),
            flow_worklist: Default::default(),
            flow_worklist_set: Default::default(),
            ssa_worklist: Default::default(),
        }
    }
}
