use crate::methods::type_map_visitor_push_type_aliases::type_map_visitor_push_type_aliases;
use crate::records::type_map_visitor::TypeMapVisitor;
use nuxie_luau_ast::records::ast_stat::AstStat;
use nuxie_luau_ast::records::ast_stat_block::AstStatBlock;

pub fn visit_ast_stat_block(this: &mut TypeMapVisitor<'_>, node: *mut AstStatBlock) -> bool {
    unsafe {
        if node.is_null() {
            return false;
        }

        let block = &mut *node;

        let alias_stack_top = type_map_visitor_push_type_aliases(this, node);

        for stat_ptr in (*block).body.as_slice() {
            let stat: &mut AstStat = &mut **stat_ptr;
            nuxie_luau_ast::visit::ast_stat_visit(stat, this);
        }

        this.pop_type_aliases(alias_stack_top);
    }

    false
}

impl TypeMapVisitor<'_> {
    pub fn visit_ast_stat_block(&mut self, node: *mut AstStatBlock) -> bool {
        visit_ast_stat_block(self, node)
    }
}
