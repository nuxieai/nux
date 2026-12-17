use crate::arena::{AstArena, AstSlice, ExprId};
use crate::records::location::Location;

#[allow(non_snake_case)]
pub fn get_location(arena: &AstArena, array: AstSlice<ExprId>) -> Location {
    let items = arena.exprs(array);
    let (Some(&first), Some(&last)) = (items.first(), items.last()) else {
        return Location::default();
    };
    Location {
        begin: arena.expr_location(first).begin,
        end: arena.expr_location(last).end,
    }
}

// Pinned overload name advertised by the dependency cards.
#[allow(unused_imports, non_snake_case)]
pub use get_location as get_location_ast_array_t;
