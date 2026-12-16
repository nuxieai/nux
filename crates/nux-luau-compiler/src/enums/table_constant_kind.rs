#[allow(non_camel_case_types)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TableConstantKind {
    #[default]
    ConstantTable,
    NotConstant,
}

impl nux_luau_common::records::dense_hash_table::DenseDefault for TableConstantKind {
    fn dense_default() -> Self {
        Self::default()
    }
}
