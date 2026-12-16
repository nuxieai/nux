use crate::enums::type_constant_folding::Type;
use crate::records::constant::{CompileConstantSlot, ConstantData};
use crate::type_aliases::compile_constant::CompileConstant;

pub fn set_compile_constant_boolean(constant: CompileConstant, b: bool) {
    let slot = constant as *mut CompileConstantSlot<'_, '_>;
    if slot.is_null() {
        return;
    }

    unsafe {
        let target = &mut (*slot).constant;
        if matches!(target.data, ConstantData::StringLengthOverflow) {
            return;
        }
        target.r#type = Type::Type_Boolean;
        target.data = ConstantData::Boolean(b);
    }
}
