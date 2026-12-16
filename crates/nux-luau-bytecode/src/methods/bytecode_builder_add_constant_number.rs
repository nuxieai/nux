use crate::enums::r#type::Type;
use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::constant::{Constant, ConstantValue};
use crate::records::constant_key::ConstantKey;

impl BytecodeBuilder<'_> {
    pub fn add_constant_number(&mut self, value: f64) -> i32 {
        let c = Constant {
            r#type: Type::Type_Number,
            value: ConstantValue::Number(value),
        };

        let k = ConstantKey {
            r#type: Type::Type_Number,
            value: value.to_bits(),
            extra1: 0,
            extra2: 0,
            extra3: 0,
        };

        self.add_constant(k, c)
    }
}
