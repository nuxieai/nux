use alloc::vec::Vec;
use nux_luau_ast::arena::LocalId;
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

#[derive(Debug)]
pub struct Exports {
    pub export_table_local: AstLocal,
    pub export_table_local_id: LocalId,
    pub exported_classes: DenseHashMap<LocalId, u8>,
    pub exported_functions: DenseHashSet<LocalId>,
    pub exported_variables: Vec<LocalId>,
    pub exported_table_cid: i32,
    pub has_exports: bool,
}

impl Exports {
    pub fn new(export_table_local: AstLocal) -> Self {
        Self {
            export_table_local,
            export_table_local_id: LocalId::SYNTHETIC_EXPORT,
            exported_classes: DenseHashMap::new(LocalId::NONE),
            exported_functions: DenseHashSet::new(LocalId::NONE),
            exported_variables: Vec::new(),
            exported_table_cid: -1,
            has_exports: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.has_exports
            && self.exports_classes_empty()
            && self.exported_functions.empty()
            && self.exported_variables.is_empty()
    }

    fn exports_classes_empty(&self) -> bool {
        self.exported_classes.size() == 0
    }
}
