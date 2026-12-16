use crate::records::string_ref::StringRef;

impl StringRef {
    #[allow(non_snake_case)]
    pub(crate) fn operator_eq(&self, other: &StringRef) -> bool {
        self == other
    }
}
