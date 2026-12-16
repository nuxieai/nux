use crate::enums::type_constant_folding::Type;
use crate::records::constant::{Constant, ConstantData};
use crate::type_aliases::compile_constant::CompileConstant;
use core::ffi::c_char;
use core::ffi::c_uint;

pub fn set_compile_constant_string(constant: CompileConstant, s: *const c_char, l: usize) {
    let target = constant as *mut Constant;
    if target.is_null() {
        return;
    }

    unsafe {
        if matches!((*target).data, ConstantData::StringLengthOverflow) {
            return;
        }
        if l > c_uint::MAX as usize {
            (*target).r#type = Type::Type_Unknown;
            (*target).string_length = 0;
            (*target).data = ConstantData::StringLengthOverflow;
        } else {
            (*target).r#type = Type::Type_String;
            (*target).string_length = l as c_uint;
            (*target).data = ConstantData::String(s);
        }
    }
}
