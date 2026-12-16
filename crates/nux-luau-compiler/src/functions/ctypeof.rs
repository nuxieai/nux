use crate::enums::type_constant_folding::Type;
use crate::functions::cstring_builtin_folding::cstring_bytes;
use crate::functions::cvar::cvar;
use crate::records::constant::{ConstStringPool, Constant};
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

pub(crate) fn ctypeof(const_strings: &mut ConstStringPool<'_>, c: &Constant) -> Constant {
    LUAU_ASSERT!(c.r#type != Type::Type_Unknown);

    match c.r#type {
        Type::Type_Nil => cstring_bytes(const_strings, b"nil"),
        Type::Type_Boolean => cstring_bytes(const_strings, b"boolean"),
        Type::Type_Number => cstring_bytes(const_strings, b"number"),
        Type::Type_Integer => cstring_bytes(const_strings, b"integer"),
        Type::Type_Vectorf | Type::Type_Vectord => cvar(), // vector can have a custom typeof name at runtime
        Type::Type_String => cstring_bytes(const_strings, b"string"),
        _ => {
            LUAU_ASSERT!(false);
            cvar()
        }
    }
}
