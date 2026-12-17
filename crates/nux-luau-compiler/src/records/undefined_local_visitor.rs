//! Generated skeleton item.
//! Node: `cxx:Record:Luau.Compiler:Compiler/src/Compiler.cpp:4789:undefined_local_visitor`
//! Source: `Compiler/src/Compiler.cpp`
//! Graph edges:
//! - declared_by: source_file Compiler/src/Compiler.cpp
//! - source_includes:
//!   - includes -> source_file Compiler/include/Luau/Compiler.h
//!   - includes -> source_file Ast/include/Luau/Ast.h
//!   - includes -> source_file Bytecode/include/Luau/BytecodeBuilder.h
//!   - includes -> source_file Common/include/Luau/Common.h
//!   - includes -> source_file Ast/include/Luau/Parser.h
//!   - includes -> source_file Common/include/Luau/InsertionOrderedMap.h
//!   - includes -> source_file Common/include/Luau/StringUtils.h
//!   - includes -> source_file Common/include/Luau/TimeTrace.h
//!   - includes -> source_file CodeGen/src/IrTranslateBuiltins.h
//!   - includes -> source_file Compiler/src/ConstantFolding.h
//!   - includes -> source_file Compiler/src/CostModel.h
//!   - includes -> source_file Compiler/src/TableShape.h
//!   - includes -> source_file Analysis/include/Luau/AutocompleteTypes.h
//!   - includes -> source_file Analysis/include/Luau/AstUtils.h
//!   - includes -> source_file Compiler/src/ValueTracking.h
//! - incoming:
//!   - declares <- source_file Compiler/src/Compiler.cpp
//!   - type_ref <- method Compiler::validateContinueUntil (Compiler/src/Compiler.cpp)
//!   - type_ref <- method Compiler::UndefinedLocalVisitor::UndefinedLocalVisitor (Compiler/src/Compiler.cpp)
//!   - type_ref <- method Compiler::UndefinedLocalVisitor::check (Compiler/src/Compiler.cpp)
//!   - type_ref <- method Compiler::UndefinedLocalVisitor::visit (Compiler/src/Compiler.cpp)
//!   - type_ref <- method Compiler::UndefinedLocalVisitor::visit (Compiler/src/Compiler.cpp)
//! - outgoing:
//!   - type_ref -> method Compiler::UndefinedLocalVisitor::UndefinedLocalVisitor (Compiler/src/Compiler.cpp)
//!   - type_ref -> record AstVisitor (Ast/include/Luau/Ast.h)
//!   - type_ref -> record Compiler (Compiler/src/Compiler.cpp)
//!   - type_ref -> record AstLocal (Ast/include/Luau/Ast.h)
//!   - type_ref -> record DenseHashSet (Common/include/Luau/DenseHash.h)
//!   - translates_to -> rust_item UndefinedLocalVisitor

use crate::records::compiler::Compiler;
use nux_luau_ast::arena::LocalId;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_visitor::AstVisitor;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

#[derive(Debug, Clone)]
pub struct UndefinedLocalVisitor<'b, 'a, 'enc> {
    pub(crate) self_: &'b Compiler<'a, 'enc>,
    pub(crate) undef: LocalId,
    pub(crate) locals: DenseHashSet<LocalId>,
}

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn undefined_local_visitor_undefined_local_visitor(
        &self,
    ) -> UndefinedLocalVisitor<'_, 'a, 'enc> {
        UndefinedLocalVisitor {
            self_: self,
            undef: LocalId::NONE,
            locals: DenseHashSet::new(LocalId::NONE),
        }
    }
}

impl UndefinedLocalVisitor<'_, '_, '_> {
    pub fn check(&mut self, local: LocalId) {
        if self.undef.is_none() && self.locals.contains(&local) {
            self.undef = local;
        }
    }

    pub fn visit_ast_expr_local(&mut self, node: &AstExprLocal) -> bool {
        if !node.upvalue {
            self.check(node.local);
        }
        false
    }

    pub fn visit_ast_expr_function(&mut self, node: &AstExprFunction) -> bool {
        let node_ptr = core::ptr::from_ref(node) as *mut AstExprFunction;
        let Some(f) = self.self_.functions.find(&node_ptr) else {
            LUAU_ASSERT!(false);
            return false;
        };

        for &uv in &f.upvals {
            let Some(uv_local) = self.self_.local(uv) else {
                continue;
            };
            let depth = uv_local.function_depth;
            LUAU_ASSERT!(depth < node.function_depth);

            if depth == node.function_depth.saturating_sub(1) {
                self.check(uv);
            }
        }
        false
    }
}

impl AstVisitor for UndefinedLocalVisitor<'_, '_, '_> {
    fn visit_expr_local(&mut self, node: &AstExprLocal) -> bool {
        self.visit_ast_expr_local(node)
    }

    fn visit_expr_function(&mut self, node: &AstExprFunction) -> bool {
        self.visit_ast_expr_function(node)
    }
}
