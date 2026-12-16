extern crate alloc;

use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_common::enums::luau_bytecode_type::{
    LuauBytecodeType, LBC_TYPE_ANY, LBC_TYPE_BOOLEAN, LBC_TYPE_BUFFER, LBC_TYPE_INTEGER,
    LBC_TYPE_INVALID, LBC_TYPE_NIL, LBC_TYPE_NUMBER, LBC_TYPE_STRING, LBC_TYPE_THREAD,
    LBC_TYPE_VECTOR,
};

#[allow(non_snake_case)]
pub(crate) fn get_primitive_type(names: &AstNameTable, name: AstName) -> LuauBytecodeType {
    match names.as_bytes(name) {
        b"nil" => LBC_TYPE_NIL,
        b"boolean" => LBC_TYPE_BOOLEAN,
        b"number" => LBC_TYPE_NUMBER,
        b"integer" => LBC_TYPE_INTEGER,
        b"string" => LBC_TYPE_STRING,
        b"thread" => LBC_TYPE_THREAD,
        b"buffer" => LBC_TYPE_BUFFER,
        b"vector" => LBC_TYPE_VECTOR,
        b"any" | b"unknown" => LBC_TYPE_ANY,
        _ => LBC_TYPE_INVALID,
    }
}
