use alloc::string::String;

#[allow(non_camel_case_types)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Token {
    pub(crate) name: String,
    pub(crate) category: String,
}
