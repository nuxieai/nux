use crate::enums::type_constant_folding::Type;
use crate::records::constant::{ConstStringPool, Constant};
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::FFlag::LuauIntegerType2;

pub fn constants_equal(la: &Constant, ra: &Constant, const_strings: &ConstStringPool<'_>) -> bool {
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
            if ra.r#type != Type::Type_String {
                return false;
            }
            let la_id = la.as_const_str();
            let ra_id = ra.as_const_str();
            la_id == ra_id
                || (la_id.len == ra_id.len && const_strings.get(la_id) == const_strings.get(ra_id))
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
