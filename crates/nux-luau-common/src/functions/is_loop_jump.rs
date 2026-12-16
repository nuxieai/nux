use crate::enums::luau_opcode::LuauOpcode;

#[allow(non_snake_case)]
pub fn isLoopJump(op: LuauOpcode) -> bool {
    matches!(
        op,
        LuauOpcode::LOP_JUMPBACK | LuauOpcode::LOP_FORGLOOP | LuauOpcode::LOP_FORNLOOP
    )
}

pub fn is_loop_jump(op: LuauOpcode) -> bool {
    isLoopJump(op)
}
