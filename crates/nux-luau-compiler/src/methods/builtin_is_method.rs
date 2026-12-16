use crate::records::builtin::Builtin;
use nux_luau_ast::records::ast_name_table::AstNameTable;

impl Builtin {
    pub fn is_method(&self, names: &AstNameTable, table: &str, name: &str) -> bool {
        names.eq_str(self.object, table) && names.eq_str(self.method, name)
    }
}
