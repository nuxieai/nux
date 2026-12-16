use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_bytecode_type::{
    LuauBytecodeType, LBC_TYPE_OPTIONAL_BIT, LBC_TYPE_TAGGED_USERDATA_BASE,
};

impl BytecodeBuilder<'_> {
    pub fn try_get_userdata_type_name(&self, type_: LuauBytecodeType) -> Option<&str> {
        // C++ `unsigned((type & ~LBC_TYPE_OPTIONAL_BIT) - LBC_TYPE_TAGGED_USERDATA_BASE)`: the
        // subtraction is done in (signed) int and cast to unsigned, so a non-userdata type wraps
        // to a huge index that fails the bounds check. The u16 subtraction here underflow-panicked.
        let index = ((type_.0 & !(LBC_TYPE_OPTIONAL_BIT.0)) as i32)
            .wrapping_sub(LBC_TYPE_TAGGED_USERDATA_BASE.0 as i32) as u32;

        self.userdata_types
            .get(index as usize)
            .map(|ty| ty.name.as_str())
    }
}
