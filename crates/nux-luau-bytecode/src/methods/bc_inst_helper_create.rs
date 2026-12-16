use crate::records::bc_function::BcFunction;
use crate::records::bc_inst_helper::BcInstHelper;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

pub trait BcInstHelperCreate {
    const OPCODE: LuauOpcode;
}

impl<'a> BcInstHelper<'a> {
    pub fn create<T>(graph: &'a mut BcFunction) -> BcInstHelper<'a>
    where
        T: BcInstHelperCreate,
    {
        let op = graph.add_inst();
        if let Some(inst) = graph.inst_op(op) {
            inst.op = T::OPCODE;
        }
        BcInstHelper::new(graph, op)
    }
}
