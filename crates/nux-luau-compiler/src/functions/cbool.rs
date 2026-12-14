use crate::enums::type_constant_folding::Type;
use crate::records::constant::{Constant, ConstantData};

pub(crate) fn cbool(v: bool) -> Constant {
    Constant {
        r#type: Type::Type_Boolean,
        string_length: 0,
        data: ConstantData::Boolean(v),
    }
}
