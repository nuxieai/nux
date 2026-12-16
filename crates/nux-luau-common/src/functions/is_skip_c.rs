use crate::enums::luau_opcode::LuauOpcode;

#[allow(non_snake_case)]
pub fn isSkipC(op: LuauOpcode) -> bool {
    matches!(op, LuauOpcode::LOP_LOADB)
}
