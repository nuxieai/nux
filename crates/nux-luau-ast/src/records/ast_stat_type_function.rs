use crate::arena::FuncId;
use crate::records::ast_name::AstName;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatTypeFunction {
    pub name: AstName,
    pub name_location: Location,
    pub body: FuncId,
    pub exported: bool,
    pub has_errors: bool,
}
