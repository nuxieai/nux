use crate::records::bc_function::BcFunction;
use crate::records::bc_inst_helper::BcInstHelper;
use crate::records::bc_op::BcOp;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

pub trait BcInstType {
    const OPCODE: i32;
}

impl<'a> BcInstHelper<'a> {
    pub fn from<T>(graph: &'a mut BcFunction, op: BcOp) -> T
    where
        T: BcInstType + From<(&'a mut BcFunction, BcOp)>,
    {
        LUAU_ASSERT!(
            graph
                .instructions
                .get(op.index as usize)
                .map(|i| i.op as i32)
                == Some(T::OPCODE)
        );
        T::from((graph, op))
    }
}
