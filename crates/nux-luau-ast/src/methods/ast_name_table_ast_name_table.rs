use crate::records::allocator::Allocator;
use crate::records::ast_name_table::AstNameTable;
use crate::records::entry::Entry;
use crate::records::lexeme::Type;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

#[allow(non_upper_case_globals)]
const kReserved: [*const core::ffi::c_char; 21] = [
    c"and".as_ptr(),
    c"break".as_ptr(),
    c"do".as_ptr(),
    c"else".as_ptr(),
    c"elseif".as_ptr(),
    c"end".as_ptr(),
    c"false".as_ptr(),
    c"for".as_ptr(),
    c"function".as_ptr(),
    c"if".as_ptr(),
    c"in".as_ptr(),
    c"local".as_ptr(),
    c"nil".as_ptr(),
    c"not".as_ptr(),
    c"or".as_ptr(),
    c"repeat".as_ptr(),
    c"return".as_ptr(),
    c"then".as_ptr(),
    c"true".as_ptr(),
    c"until".as_ptr(),
    c"while".as_ptr(),
];

impl AstNameTable {
    pub fn new(allocator: &mut Allocator) -> Self {
        let mut table = Self {
            // C++ pre-sizes the set to 128 buckets; DenseHashSet::new grows on
            // demand from the empty sentinel (a non-observable difference).
            data: DenseHashSet::new(Entry {
                value: crate::records::ast_name::AstName {
                    value: core::ptr::null(),
                },
                length: 0,
                r#type: Type::Eof,
            }),
            allocator: allocator as *mut Allocator,
        };

        for i in (Type::Reserved_BEGIN.0)..(Type::Reserved_END.0) {
            let index = i.saturating_sub(Type::Reserved_BEGIN.0) as usize;
            if let Some(&reserved) = kReserved.get(index) {
                table.add_static(reserved, Type(i));
            }
        }

        table
    }
}

#[allow(non_snake_case)]
pub fn ast_name_table_ast_name_table(allocator: &mut Allocator) -> AstNameTable {
    AstNameTable::new(allocator)
}
