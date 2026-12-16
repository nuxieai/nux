use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_instantiate::AstExprInstantiate;
use crate::records::cst_expr_explicit_type_instantiation::CstExprExplicitTypeInstantiation;
use crate::records::cst_type_instantiation::CstTypeInstantiation;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::records::position::Position;

impl Parser<'_, '_> {
    pub fn parse_explicit_type_instantiation_expr(
        &mut self,
        start: Position,
        based_on_expr: &mut AstExpr,
    ) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        let mut instantiation = CstTypeInstantiation::default();
        let mut end_location = Location::default();
        let types_or_packs = self.parse_type_instantiation_expr(
            if self.options.store_cst_data {
                Some(&mut instantiation)
            } else {
                None
            },
            Some(&mut end_location),
        )?;

        let expr = self.alloc(AstExprInstantiate::new(
            Location::new(start, end_location.end),
            based_on_expr as *mut AstExpr,
            types_or_packs,
        ));

        if self.options.store_cst_data {
            let cst_node = self.alloc(CstExprExplicitTypeInstantiation::new(instantiation));
            self.cst_node_map.try_insert(
                expr as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }

        Ok(expr as *mut AstExpr)
    }
}
