use crate::enums::type_constant_folding::Type;
use crate::records::constant::Constant;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::FFlag::LuauIntegerType2;

pub fn constants_equal(la: &Constant, ra: &Constant) -> bool {
    LUAU_ASSERT!(la.r#type != Type::Type_Unknown && ra.r#type != Type::Type_Unknown);

    match la.r#type {
        Type::Type_Nil => ra.r#type == Type::Type_Nil,
        Type::Type_Boolean => {
            ra.r#type == Type::Type_Boolean && la.data.as_bool() == ra.data.as_bool()
        }
        Type::Type_Number => {
            ra.r#type == Type::Type_Number && la.data.as_number() == ra.data.as_number()
        }
        Type::Type_Vectorf => {
            ra.r#type == Type::Type_Vectorf && la.data.as_vectorf() == ra.data.as_vectorf()
        }
        Type::Type_Vectord => {
            ra.r#type == Type::Type_Vectord && la.data.as_vectord() == ra.data.as_vectord()
        }
        Type::Type_String => {
            ra.r#type == Type::Type_String
                && la.string_length == ra.string_length
                && unsafe {
                    std::slice::from_raw_parts(
                        la.data.as_string() as *const u8,
                        la.string_length as usize,
                    ) == std::slice::from_raw_parts(
                        ra.data.as_string() as *const u8,
                        ra.string_length as usize,
                    )
                }
        }
        Type::Type_Table => {
            ra.r#type == Type::Type_Table && la.data.as_table() == ra.data.as_table()
        }
        Type::Type_Integer => {
            if LuauIntegerType2.get() {
                ra.r#type == Type::Type_Integer && la.data.as_integer64() == ra.data.as_integer64()
            } else {
                LUAU_ASSERT!(false);
                false
            }
        }
        _ => {
            LUAU_ASSERT!(false);
            false
        }
    }
}
