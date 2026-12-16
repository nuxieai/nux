//! Inline port of `luau/tests/AstVisitor.test.cpp` (`TEST_SUITE("AstVisitorTest")`).
//! Verifies the parser + AST visitor traversal end to end: a tracking visitor
//! records every node it's offered, and the tests assert the exact node
//! sequence (and RTTI class) for parsed snippets.
//!
//! Two visitor variants mirror the C++ fixtures:
//! - `Tracking` overrides only the base node hook, so it never descends into
//!   type annotations (the trait's `visit_type` defaults to `false`).
//! - `TrackingWiths` also records/descends types (C++ `AstTypeVisitorTrackingWiths`).

#![cfg(test)]

use crate::records::allocator::Allocator;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_constant_number::AstExprConstantNumber;
use crate::records::ast_name_table::AstNameTable;
use crate::records::ast_node::AstNode;
use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_block::AstStatBlock;
use crate::records::ast_stat_local::AstStatLocal;
use crate::records::ast_type::AstType;
use crate::records::ast_type_pack::AstTypePack;
use crate::records::ast_type_reference::AstTypeReference;
use crate::records::ast_visitor::AstVisitor;
use crate::records::parse_options::ParseOptions;
use crate::records::parser::Parser;
use crate::rtti::AstNodeClass;
use crate::visit::AstVisitable;

#[derive(Default)]
struct Tracking {
    nodes: Vec<AstNode>,
}

impl AstVisitor for Tracking {
    fn visit_node(&mut self, node: &AstNode) -> bool {
        self.nodes.push(node.clone());
        true
    }
}

#[derive(Default)]
struct TrackingWiths {
    nodes: Vec<AstNode>,
}

impl AstVisitor for TrackingWiths {
    fn visit_node(&mut self, node: &AstNode) -> bool {
        self.nodes.push(node.clone());
        true
    }

    fn visit_type(&mut self, node: &AstType) -> bool {
        self.nodes.push(node.base.clone());
        true
    }
}

fn is<T: AstNodeClass>(node: &AstNode) -> bool {
    node.is::<T>()
}

/// Parse `src` (requiring no errors) and hand the root block to `f`.
fn with_block(src: &str, f: impl FnOnce(&AstStatBlock)) {
    let mut allocator = Allocator::allocator();
    let mut names = AstNameTable::new(&mut allocator);
    let result = Parser::parse(
        src,
        src.len(),
        &mut names,
        &mut allocator,
        ParseOptions::default(),
    );
    assert!(
        result.errors.is_empty(),
        "unexpected parse errors: {}",
        result.errors.len()
    );
    assert!(!result.root.is_null(), "expected non-null parse root");
    let block = unsafe { &*result.root };
    f(block);
}

#[test]
fn type_annotations_are_not_visited() {
    with_block("local a: A<number>\n", |block| {
        let mut v = Tracking::default();
        block.visit(&mut v);
        // Only the block and the local — the annotation and its type argument
        // are NOT visited (visit_type defaults to false).
        assert!(is::<AstStatBlock>(&v.nodes[0]));
        assert!(is::<AstStatLocal>(&v.nodes[1]));
        assert_eq!(v.nodes.len(), 2);
    });
}

#[test]
fn local_two_bindings() {
    with_block("local a, b\n", |block| {
        let mut v = Tracking::default();
        block.visit(&mut v);
        assert!(is::<AstStatBlock>(&v.nodes[0]));
        assert!(is::<AstStatLocal>(&v.nodes[1]));
        assert_eq!(v.nodes.len(), 2);
    });
}

#[test]
fn local_two_annotated_bindings() {
    with_block("local a: A, b: B<number>\n", |block| {
        let mut v = TrackingWiths::default();
        block.visit(&mut v);
        assert!(is::<AstStatBlock>(&v.nodes[0]));
        assert!(is::<AstStatLocal>(&v.nodes[1]));
        assert!(is::<AstTypeReference>(&v.nodes[2]));
        assert!(is::<AstTypeReference>(&v.nodes[3]));
        assert!(is::<AstTypeReference>(&v.nodes[4]));
    });
}

#[test]
fn local_two_annotated_bindings_with_two_values() {
    with_block("local a: A, b: B<number> = 1, 2\n", |block| {
        let mut v = TrackingWiths::default();
        block.visit(&mut v);
        assert!(is::<AstStatBlock>(&v.nodes[0]));
        assert!(is::<AstStatLocal>(&v.nodes[1]));
        assert!(is::<AstTypeReference>(&v.nodes[2]));
        assert!(is::<AstTypeReference>(&v.nodes[3]));
        assert!(is::<AstTypeReference>(&v.nodes[4]));
        assert!(is::<AstExprConstantNumber>(&v.nodes[5]));
        assert!(is::<AstExprConstantNumber>(&v.nodes[6]));
    });
}

#[test]
fn typed_fallback_chains_reach_category_hooks() {
    #[derive(Default)]
    struct CategoryCounter {
        stats: usize,
        exprs: usize,
        types: usize,
        type_packs: usize,
        numbers: Vec<f64>,
    }

    impl AstVisitor for CategoryCounter {
        fn visit_stat(&mut self, _node: &AstStat) -> bool {
            self.stats += 1;
            true
        }

        fn visit_expr(&mut self, _node: &AstExpr) -> bool {
            self.exprs += 1;
            true
        }

        fn visit_expr_constant_number(&mut self, node: &AstExprConstantNumber) -> bool {
            self.numbers.push(node.value);
            self.visit_expr(&node.base)
        }

        fn visit_type(&mut self, _node: &AstType) -> bool {
            self.types += 1;
            true
        }

        fn visit_type_pack(&mut self, _node: &AstTypePack) -> bool {
            self.type_packs += 1;
            true
        }
    }

    with_block(
        "local function f(x: number): (string, ...boolean)\n  return x + 42\nend\n",
        |block| {
            let mut v = CategoryCounter::default();
            block.visit(&mut v);
            assert!(v.stats >= 3); // block, local function, body block, return
            assert!(v.exprs >= 4); // function, binary, local x, number 42
            assert!(v.types >= 3); // number, string, boolean
            assert!(v.type_packs >= 2); // explicit return pack + variadic tail pack
            assert_eq!(v.numbers, vec![42.0]);
        },
    );
}
