//! Generated skeleton item.
//! Node: `cxx:Record:Luau.Compiler:Compiler/src/Compiler.cpp:4860:return_visitor`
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
//!   - type_ref <- method Compiler::compileFunction (Compiler/src/Compiler.cpp)
//!   - type_ref <- method Compiler::ReturnVisitor::ReturnVisitor (Compiler/src/Compiler.cpp)
//!   - type_ref <- method Compiler::ReturnVisitor::visit (Compiler/src/Compiler.cpp)
//!   - type_ref <- method Compiler::ReturnVisitor::visit (Compiler/src/Compiler.cpp)
//! - outgoing:
//!   - type_ref -> method Compiler::ReturnVisitor::ReturnVisitor (Compiler/src/Compiler.cpp)
//!   - type_ref -> record AstVisitor (Ast/include/Luau/Ast.h)
//!   - type_ref -> record Compiler (Compiler/src/Compiler.cpp)
//!   - translates_to -> rust_item ReturnVisitor

use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_stat_return::AstStatReturn;
use nux_luau_ast::records::ast_visitor::AstVisitor;

#[derive(Debug)]
pub struct ReturnVisitor<'b, 'a, 'enc> {
    pub(crate) self_: &'b mut Compiler<'a, 'enc>,
    pub(crate) returns_one: bool,
}

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn return_visitor_return_visitor(&mut self) -> ReturnVisitor<'_, 'a, 'enc> {
        ReturnVisitor {
            self_: self,
            returns_one: true,
        }
    }
}

impl ReturnVisitor<'_, '_, '_> {
    pub fn visit_ast_expr(&mut self, _expr: *mut AstExpr) -> bool {
        false
    }

    pub fn visit_ast_stat_return(&mut self, stat: *mut AstStatReturn) -> bool {
        unsafe {
            self.returns_one &=
                (*stat).list.size == 1 && !self.self_.is_expr_mult_ret(*(*stat).list.data.add(0));
        }
        false
    }
}

impl AstVisitor for ReturnVisitor<'_, '_, '_> {
    fn visit_expr(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr(node.cast())
    }

    fn visit_stat_return(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_return(node.cast())
    }
}
