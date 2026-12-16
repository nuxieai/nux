use crate::enums::type_constant_folding::Type;
use crate::records::constant::{Constant, ConstantData};

pub(crate) fn cbool(v: bool) -> Constant {
    Constant {
        r#type: Type::Type_Boolean,
        data: ConstantData::Boolean(v),
    }
}
