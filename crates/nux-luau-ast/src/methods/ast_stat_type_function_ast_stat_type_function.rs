use crate::arena::FuncId;
use crate::records::ast_name::AstName;
use crate::records::ast_stat_type_function::AstStatTypeFunction;
use crate::records::location::Location;

impl AstStatTypeFunction {
    pub const fn new(
        name: AstName,
        name_location: Location,
        body: FuncId,
        exported: bool,
        has_errors: bool,
    ) -> Self {
        Self {
            name,
            name_location,
            body,
            exported,
            has_errors,
        }
    }
}

#[allow(non_snake_case)]
pub const fn ast_stat_type_function_ast_stat_type_function(
    name: AstName,
    name_location: Location,
    body: FuncId,
    exported: bool,
    has_errors: bool,
) -> AstStatTypeFunction {
    AstStatTypeFunction::new(name, name_location, body, exported, has_errors)
}
