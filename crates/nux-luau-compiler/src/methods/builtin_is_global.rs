use crate::records::builtin::Builtin;
use nux_luau_ast::records::ast_name_table::AstNameTable;

impl Builtin {
    pub fn is_global(&self, names: &AstNameTable, name: &str) -> bool {
        self.object.is_empty() && names.eq_str(self.method, name)
    }
}
