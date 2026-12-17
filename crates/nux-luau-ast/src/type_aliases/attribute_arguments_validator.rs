use crate::arena::{AstArena, AstSlice, ExprId};
use crate::records::location::Location;
use alloc::string::String;
use alloc::vec::Vec;

#[allow(non_camel_case_types)]
pub type AttributeArgumentsValidator =
    alloc::boxed::Box<dyn Fn(&AstArena, Location, AstSlice<ExprId>) -> Vec<(Location, String)>>;
