use crate::arena::AstArena;
use crate::records::ast_type_list::AstTypeList;
use crate::records::location::Location;

#[allow(non_snake_case)]
pub fn get_location(arena: &AstArena, type_list: &AstTypeList) -> Location {
    let mut result = Location::default();

    let types = arena.types(type_list.types);
    if let (Some(&first), Some(&last)) = (types.first(), types.last()) {
        result = Location {
            begin: arena.type_location(first).begin,
            end: arena.type_location(last).end,
        };
    }

    if type_list.tail_type.is_some() {
        result.end = arena.type_pack_location(type_list.tail_type).end;
    }

    result
}

// Pinned overload name advertised by the dependency cards.
#[allow(unused_imports, non_snake_case)]
pub use get_location as get_location_ast_type_list;
