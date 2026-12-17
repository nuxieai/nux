use crate::arena::AstSlice;

#[derive(Debug, Clone, Copy)]
pub struct AstTypeSingletonString {
    pub value: AstSlice<u8>,
}
