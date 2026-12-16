use crate::enums::r#type::Type;
use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn validate_const_type(&self, cid: i32, const_type: Type) {
        LUAU_ASSERT!(usize::try_from(cid)
            .ok()
            .and_then(|i| self.constants.get(i))
            .is_some_and(|c| c.r#type == const_type));
    }
}
