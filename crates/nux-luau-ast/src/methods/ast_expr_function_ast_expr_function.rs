use crate::arena::{AstSlice, AttrId, GenericTypeId, GenericTypePackId, LocalId, TypePackId};
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_function::AstExprFunction;
use crate::records::ast_name::AstName;
use crate::records::ast_node::AstNode;
use crate::records::ast_stat_block::AstStatBlock;
use crate::records::location::Location;
use crate::rtti::AstNodeClass;

impl AstExprFunction {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        location: Location,
        attributes: AstSlice<AttrId>,
        generics: AstSlice<GenericTypeId>,
        generic_packs: AstSlice<GenericTypePackId>,
        self_: LocalId,
        args: AstSlice<LocalId>,
        vararg: bool,
        vararg_location: Location,
        body: *mut AstStatBlock,
        function_depth: usize,
        debugname: AstName,
        return_annotation: TypePackId,
        vararg_annotation: TypePackId,
        arg_location: Option<Location>,
    ) -> Self {
        Self {
            base: AstExpr {
                base: AstNode {
                    class_index: <Self as AstNodeClass>::CLASS_INDEX,
                    location,
                },
            },
            attributes,
            generics,
            generic_packs,
            self_,
            args,
            return_annotation,
            vararg,
            vararg_location,
            vararg_annotation,
            body,
            function_depth,
            debugname,
            arg_location,
        }
    }
}
