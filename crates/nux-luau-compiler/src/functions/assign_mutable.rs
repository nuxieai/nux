use alloc::string::String;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;

use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::global::Global;
use crate::records::compile_options::lookup_ast_name;

#[inline]
pub(crate) fn assign_mutable(
    globals: &mut DenseHashMap<AstName, Global>,
    names: &AstNameTable,
    mutable_globals: &[String],
) {
    let name = names.get(c"_G".as_ptr());
    if !name.value.is_null() {
        *globals.get_or_insert(name) = Global::Mutable;
    }

    for global_name in mutable_globals {
        let name = lookup_ast_name(names, global_name);
        if !name.value.is_null() {
            *globals.get_or_insert(name) = Global::Mutable;
        }
    }
}
