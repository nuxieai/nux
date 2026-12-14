use crate::enums::type_constant_folding::Type;
use crate::records::constant::Constant;
use core::ffi::c_char;
use nux_luau_ast::records::ast_array::AstArray;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Constant {
    pub fn get_string(&self) -> AstArray<c_char> {
        LUAU_ASSERT!(self.r#type == Type::Type_String);
        AstArray {
            data: self.data.as_string() as *mut c_char,
            size: self.string_length as usize,
        }
    }
}
