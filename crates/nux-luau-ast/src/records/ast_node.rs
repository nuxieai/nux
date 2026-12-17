//! Base location/metadata record shared by arena-stored AST nodes (`AstAttr`,
//! `AstGenericType`, `AstGenericTypePack`) and [`crate::records::ast_visitor::AstVisitor::visit_node`].

use crate::records::location::Location;

#[derive(Debug, Clone)]
pub struct AstNode {
    pub class_index: i32,
    pub location: Location,
}
