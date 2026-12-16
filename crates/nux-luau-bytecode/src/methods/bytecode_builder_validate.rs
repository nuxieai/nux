use crate::records::bytecode_builder::BytecodeBuilder;

impl BytecodeBuilder<'_> {
    pub fn validate(&self) {
        self.validate_instructions();
        self.validate_variadic();
    }
}
