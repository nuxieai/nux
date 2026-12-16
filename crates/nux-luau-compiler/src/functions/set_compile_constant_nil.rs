use crate::enums::type_constant_folding::Type;
use crate::records::constant::{CompileConstantSlot, ConstantData};
use crate::type_aliases::compile_constant::CompileConstant;

pub fn set_compile_constant_nil(constant: CompileConstant) {
    let slot = constant as *mut CompileConstantSlot<'_, '_>;
    if slot.is_null() {
        return;
    }

    unsafe {
        let target = &mut (*slot).constant;
        if matches!(target.data, ConstantData::StringLengthOverflow) {
            return;
        }
        target.r#type = Type::Type_Nil;
        target.data = ConstantData::None;
    }
}
