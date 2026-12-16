use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::typed_upval::TypedUpval;
use nux_luau_common::enums::luau_bytecode_type::LuauBytecodeType;

impl BytecodeBuilder<'_> {
    pub fn push_upval_type_info(&mut self, r#type: LuauBytecodeType) {
        let upval = TypedUpval { r#type };
        self.typed_upvals.push(upval);
    }
}
