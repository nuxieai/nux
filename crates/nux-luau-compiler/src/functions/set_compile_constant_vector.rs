use crate::enums::type_constant_folding::Type;
use crate::records::constant::{Constant, ConstantData};
use crate::type_aliases::compile_constant::CompileConstant;

pub fn set_compile_constant_vector(constant: CompileConstant, x: f32, y: f32, z: f32, w: f32) {
    let target = constant as *mut Constant;
    if target.is_null() {
        return;
    }

    unsafe {
        if matches!((*target).data, ConstantData::StringLengthOverflow) {
            return;
        }
        (*target).r#type = Type::Type_Vectorf;
        (*target).data = ConstantData::Vectorf([x, y, z, w]);
    }
}
