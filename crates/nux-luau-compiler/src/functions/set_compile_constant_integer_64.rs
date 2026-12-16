use crate::enums::type_constant_folding::Type;
use crate::records::constant::{Constant, ConstantData};
use crate::type_aliases::compile_constant::CompileConstant;

pub fn set_compile_constant_integer_64(constant: CompileConstant, l: i64) {
    let target = constant as *mut Constant;
    if target.is_null() {
        return;
    }

    unsafe {
        if matches!((*target).data, ConstantData::StringLengthOverflow) {
            return;
        }
        (*target).r#type = Type::Type_Integer;
        (*target).data = ConstantData::Integer64(l);
    }
}
