use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::userdata_type::UserdataType;

impl BytecodeBuilder<'_> {
    pub fn add_userdata_type(&mut self, name: &str) -> u32 {
        let id = self.userdata_types.len() as u32;
        self.userdata_types.push(UserdataType {
            name: name.to_string(),
            ..UserdataType::default()
        });
        id
    }
}
