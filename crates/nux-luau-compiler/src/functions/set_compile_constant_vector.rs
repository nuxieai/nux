use crate::enums::type_constant_folding::Type;
use crate::records::constant::{CompileConstantSlot, ConstantData};
use crate::type_aliases::compile_constant::CompileConstant;

pub fn set_compile_constant_vector(constant: CompileConstant, x: f32, y: f32, z: f32, w: f32) {
    let slot = constant as *mut CompileConstantSlot<'_, '_>;
    if slot.is_null() {
        return;
    }

    unsafe {
        let target = &mut (*slot).constant;
        if matches!(target.data, ConstantData::StringLengthOverflow) {
            return;
        }
        target.r#type = Type::Type_Vectorf;
        target.data = ConstantData::Vectorf([x, y, z, w]);
    }
}
