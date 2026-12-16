use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_instantiate::AstExprInstantiate;
use crate::records::ast_node::AstNode;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::records::position::Position;

impl Parser<'_, '_> {
    pub fn parse_explicit_type_instantiation_expr(
        &mut self,
        start: Position,
        based_on_expr: &mut AstExpr,
    ) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        let mut end_location = Location::default();
        let (types_or_packs, cst_slot) = self
            .parse_type_instantiation_expr(self.options.store_cst_data, Some(&mut end_location))?;

        let expr = self.alloc(AstExprInstantiate::new(
            Location::new(start, end_location.end),
            based_on_expr as *mut AstExpr,
            types_or_packs,
        ));

        if let Some(slot) = cst_slot {
            self.record_cst_expr_explicit_type_instantiation(expr as *mut AstNode, slot);
        }

        Ok(expr as *mut AstExpr)
    }
}
