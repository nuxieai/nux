//! Inline port of `luau/tests/AstVisitor.test.cpp` (`TEST_SUITE("AstVisitorTest")`).
//! Verifies the parser + AST visitor traversal end to end: a tracking visitor
//! records every node it's offered, and the tests assert the exact node
//! sequence for parsed snippets.
//!
//! Two visitor variants mirror the C++ fixtures:
//! - `Tracking` overrides `visit_node` and `visit_stat`, so it never descends
//!   into type annotations (the trait's `visit_type` defaults to `false`).
//! - `TrackingWiths` also records/descends types (C++ `AstTypeVisitorTrackingWiths`).

#![cfg(test)]

use crate::arena::{AstArena, BlockId, ExprId};
use crate::records::allocator::Allocator;
use crate::records::ast_expr::{AstExprKind, AstExprNode};
use crate::records::ast_expr_constant_number::AstExprConstantNumber;
use crate::records::ast_name_table::AstNameTable;
use crate::records::ast_node::AstNode;
use crate::records::ast_stat::{AstStatKind, AstStatNode};
use crate::records::ast_type::{AstTypeKind, AstTypeNode};
use crate::records::ast_type_pack::AstTypePackNode;
use crate::records::ast_visitor::AstVisitor;
use crate::records::parse_options::ParseOptions;
use crate::records::parser::Parser;
use crate::visit::ast_stat_block_visit;

enum VisitedEntry {
    Node(AstNode),
    Expr(AstExprNode),
    Stat(AstStatNode),
    Type(AstTypeNode),
}

#[derive(Default)]
struct Tracking {
    nodes: Vec<VisitedEntry>,
}

impl AstVisitor for Tracking {
    fn visit_node(&mut self, node: &AstNode) -> bool {
        self.nodes.push(VisitedEntry::Node(node.clone()));
        true
    }

    fn visit_expr(&mut self, _id: ExprId, node: &AstExprNode) -> bool {
        self.nodes.push(VisitedEntry::Expr(*node));
        true
    }

    fn visit_stat(&mut self, node: &AstStatNode) -> bool {
        self.nodes.push(VisitedEntry::Stat(*node));
        true
    }
}

#[derive(Default)]
struct TrackingWiths {
    nodes: Vec<VisitedEntry>,
}

impl AstVisitor for TrackingWiths {
    fn visit_node(&mut self, node: &AstNode) -> bool {
        self.nodes.push(VisitedEntry::Node(node.clone()));
        true
    }

    fn visit_expr(&mut self, _id: ExprId, node: &AstExprNode) -> bool {
        self.nodes.push(VisitedEntry::Expr(*node));
        true
    }

    fn visit_stat(&mut self, node: &AstStatNode) -> bool {
        self.nodes.push(VisitedEntry::Stat(*node));
        true
    }

    fn visit_type(&mut self, node: &AstTypeNode) -> bool {
        self.nodes.push(VisitedEntry::Type(*node));
        true
    }
}

fn entry_is_expr_number(entry: &VisitedEntry) -> bool {
    matches!(
        entry,
        VisitedEntry::Expr(node) if matches!(node.kind, AstExprKind::ConstantNumber(_))
    )
}

fn entry_is_stat_block(entry: &VisitedEntry) -> bool {
    matches!(
        entry,
        VisitedEntry::Stat(node) if matches!(node.kind, AstStatKind::Block(_))
    )
}

fn entry_is_stat_local(entry: &VisitedEntry) -> bool {
    matches!(
        entry,
        VisitedEntry::Stat(node) if matches!(node.kind, AstStatKind::Local(_))
    )
}

fn entry_is_type_ref(entry: &VisitedEntry) -> bool {
    matches!(
        entry,
        VisitedEntry::Type(node) if matches!(node.kind, AstTypeKind::Reference(_))
    )
}

/// Parse `src` using `names` and `options` (requiring no errors) and hand the
/// root block, arena, and interned name table to `f`.
fn with_block_in_names(
    src: &str,
    names: &mut AstNameTable,
    options: ParseOptions,
    f: impl FnOnce(&AstArena, BlockId, &AstNameTable),
) {
    let mut allocator = Allocator::allocator();
    let result = Parser::parse(src, src.len(), names, &mut allocator, options);
    assert!(
        result.errors.is_empty(),
        "unexpected parse errors: {}",
        result.errors.len()
    );
    assert!(result.root.is_some(), "expected valid parse root");
    f(&result.arena, result.root, names);
}

/// Parse `src` with `options` (requiring no errors) and hand the root block,
/// arena, and interned name table to `f`.
fn with_block_opts(
    src: &str,
    options: ParseOptions,
    f: impl FnOnce(&AstArena, BlockId, &AstNameTable),
) {
    let mut names = AstNameTable::new();
    with_block_in_names(src, &mut names, options, f);
}

/// Parse `src` (requiring no errors) and hand the arena and root block to `f`.
fn with_block(src: &str, f: impl FnOnce(&AstArena, BlockId)) {
    with_block_opts(src, ParseOptions::default(), |arena, block, _| {
        f(arena, block)
    });
}

#[test]
fn type_annotations_are_not_visited() {
    with_block("local a: A<number>\n", |arena, block| {
        let mut v = Tracking::default();
        ast_stat_block_visit(arena, block, &mut v);
        // Only the block and the local — the annotation and its type argument
        // are NOT visited (visit_type defaults to false).
        assert!(entry_is_stat_block(&v.nodes[0]));
        assert!(entry_is_stat_local(&v.nodes[1]));
        assert_eq!(v.nodes.len(), 2);
    });
}

#[test]
fn local_two_bindings() {
    with_block("local a, b\n", |arena, block| {
        let mut v = Tracking::default();
        ast_stat_block_visit(arena, block, &mut v);
        assert!(entry_is_stat_block(&v.nodes[0]));
        assert!(entry_is_stat_local(&v.nodes[1]));
        assert_eq!(v.nodes.len(), 2);
    });
}

#[test]
fn local_two_annotated_bindings() {
    with_block("local a: A, b: B<number>\n", |arena, block| {
        let mut v = TrackingWiths::default();
        ast_stat_block_visit(arena, block, &mut v);
        assert!(entry_is_stat_block(&v.nodes[0]));
        assert!(entry_is_stat_local(&v.nodes[1]));
        assert!(entry_is_type_ref(&v.nodes[2]));
        assert!(entry_is_type_ref(&v.nodes[3]));
        assert!(entry_is_type_ref(&v.nodes[4]));
    });
}

#[test]
fn local_two_annotated_bindings_with_two_values() {
    with_block("local a: A, b: B<number> = 1, 2\n", |arena, block| {
        let mut v = TrackingWiths::default();
        ast_stat_block_visit(arena, block, &mut v);
        assert!(entry_is_stat_block(&v.nodes[0]));
        assert!(entry_is_stat_local(&v.nodes[1]));
        assert!(entry_is_type_ref(&v.nodes[2]));
        assert!(entry_is_type_ref(&v.nodes[3]));
        assert!(entry_is_type_ref(&v.nodes[4]));
        assert!(entry_is_expr_number(&v.nodes[5]));
        assert!(entry_is_expr_number(&v.nodes[6]));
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
        fn visit_stat(&mut self, _node: &AstStatNode) -> bool {
            self.stats += 1;
            true
        }

        fn visit_expr(&mut self, _id: ExprId, _node: &AstExprNode) -> bool {
            self.exprs += 1;
            true
        }

        fn visit_expr_constant_number(
            &mut self,
            id: ExprId,
            node: &AstExprNode,
            expr: &AstExprConstantNumber,
        ) -> bool {
            self.numbers.push(expr.value);
            self.visit_expr(id, node)
        }

        fn visit_type(&mut self, _node: &AstTypeNode) -> bool {
            self.types += 1;
            true
        }

        fn visit_type_pack(&mut self, _node: &AstTypePackNode) -> bool {
            self.type_packs += 1;
            true
        }
    }

    with_block(
        "local function f(x: number): (string, ...boolean)\n  return x + 42\nend\n",
        |arena, block| {
            let mut v = CategoryCounter::default();
            ast_stat_block_visit(arena, block, &mut v);
            assert!(v.stats >= 3); // block, local function, body block, return
            assert!(v.exprs >= 4); // function, binary, local x, number 42
            assert!(v.types >= 3); // number, string, boolean
            assert!(v.type_packs >= 2); // explicit return pack + variadic tail pack
            assert_eq!(v.numbers, vec![42.0]);
        },
    );
}

#[test]
fn quoted_empty_string_property_names_intern_as_nonzero_ast_names() {
    use crate::records::ast_name::AstName;
    use crate::records::ast_stat_declare_extern_type::AstStatDeclareExternType;
    use crate::records::ast_type_table::AstTypeTable;

    struct PropCollector<'a> {
        arena: &'a AstArena,
        table_props: Vec<AstName>,
        extern_props: Vec<AstName>,
    }

    impl AstVisitor for PropCollector<'_> {
        fn visit_type_table(&mut self, _node: &AstTypeNode, ty: &AstTypeTable) -> bool {
            for prop in self.arena.table_props(ty.props) {
                self.table_props.push(prop.name);
            }
            false
        }

        fn visit_stat_declare_extern_type(
            &mut self,
            _node: &AstStatNode,
            stat: &AstStatDeclareExternType,
        ) -> bool {
            for prop in self.arena.declared_extern_type_props(stat.props) {
                self.extern_props.push(prop.name);
            }
            false
        }
    }

    let opts = ParseOptions {
        allow_declaration_syntax: true,
        ..ParseOptions::default()
    };
    with_block_opts(
        "type T = { [\"\"]: number }\ndeclare extern type E with\n  [\"\"]: number\nend\n",
        opts,
        |arena, block, names| {
            let mut v = PropCollector {
                arena,
                table_props: Vec::new(),
                extern_props: Vec::new(),
            };
            ast_stat_block_visit(arena, block, &mut v);
            assert_eq!(v.table_props.len(), 1);
            assert_eq!(v.extern_props.len(), 1);
            let table_name = v.table_props[0];
            let extern_name = v.extern_props[0];
            assert!(!table_name.is_empty());
            assert_eq!(table_name, extern_name);
            assert!(names.eq_bytes(table_name, b""));
            assert!(names.eq_str(table_name, ""));
            assert!(!names.eq_bytes(AstName::NONE, b""));
        },
    );
}

#[test]
fn fragment_resume_preserves_inherited_locals_without_id_collision() {
    use crate::arena::LocalId;
    use crate::records::ast_expr_global::AstExprGlobal;
    use crate::records::ast_expr_local::AstExprLocal;
    use crate::records::ast_name::AstName;
    use crate::records::fragment_parse_resume_settings::FragmentParseResumeSettings;
    use crate::records::position::Position;
    use nux_luau_common::records::dense_hash_map::DenseHashMap;

    #[derive(Default)]
    struct NameRefCollector {
        locals: Vec<LocalId>,
        globals: Vec<AstName>,
    }

    impl AstVisitor for NameRefCollector {
        fn visit_expr_local(
            &mut self,
            _id: ExprId,
            _node: &AstExprNode,
            expr: &AstExprLocal,
        ) -> bool {
            self.locals.push(expr.local);
            false
        }

        fn visit_expr_global(
            &mut self,
            _id: ExprId,
            _node: &AstExprNode,
            expr: &AstExprGlobal,
        ) -> bool {
            self.globals.push(expr.name);
            false
        }
    }

    let mut names = AstNameTable::new();
    let mut initial_allocator = Allocator::allocator();
    let prefix = "local outer = 1\n";
    let first = Parser::parse(
        prefix,
        prefix.len(),
        &mut names,
        &mut initial_allocator,
        ParseOptions::default(),
    );
    assert!(first.errors.is_empty());
    let outer_id = LocalId::from_index(0).expect("first local id");
    let outer_name = first.arena.local(outer_id).expect("outer local").name;
    assert!(names.eq_str(outer_name, "outer"));

    let mut local_map = DenseHashMap::new(AstName::default());
    local_map.set(outer_name, outer_id);
    let settings = FragmentParseResumeSettings::new(
        first.arena.clone(),
        local_map,
        vec![outer_id],
        Position::new(1, 0),
    );

    // Case 1: bare reference to inherited local resolves as AstExprLocal, not AstExprGlobal.
    with_block_in_names(
        "return outer\n",
        &mut names,
        ParseOptions {
            parse_fragment: Some(settings.clone()),
            ..ParseOptions::default()
        },
        |arena, block, names| {
            let mut collector = NameRefCollector::default();
            ast_stat_block_visit(arena, block, &mut collector);
            assert!(collector.globals.is_empty(), "outer resolved as global");
            assert_eq!(collector.locals, vec![outer_id]);
            let resolved = arena.local(collector.locals[0]).expect("resolved outer");
            assert!(names.eq_str(resolved.name, "outer"));
        },
    );

    // Case 2: declaring a new local in the resumed fragment must not reuse outer's LocalId.
    with_block_in_names(
        "local unrelated = 42\nreturn outer, unrelated\n",
        &mut names,
        ParseOptions {
            parse_fragment: Some(settings),
            ..ParseOptions::default()
        },
        |arena, block, names| {
            let mut collector = NameRefCollector::default();
            ast_stat_block_visit(arena, block, &mut collector);
            assert!(collector.globals.is_empty(), "outer resolved as global");
            assert_eq!(collector.locals.len(), 2);
            assert_eq!(collector.locals[0], outer_id);
            assert_ne!(collector.locals[1], outer_id);
            let outer_local = arena.local(collector.locals[0]).expect("outer local");
            let unrelated_local = arena.local(collector.locals[1]).expect("unrelated local");
            assert!(names.eq_str(outer_local.name, "outer"));
            assert!(names.eq_str(unrelated_local.name, "unrelated"));
        },
    );
}

#[test]
fn arena_type_visitor_covers_generics_singleton_strings_and_parse_type_entrypoint() {
    use crate::records::ast_generic_type::AstGenericType;
    use crate::records::ast_generic_type_pack::AstGenericTypePack;
    use crate::records::ast_type_singleton_string::AstTypeSingletonString;

    struct TypeDetailCollector<'a> {
        arena: &'a AstArena,
        generic_types: usize,
        generic_type_packs: usize,
        singleton_strings: Vec<Vec<u8>>,
        type_nodes: usize,
        type_packs: usize,
    }

    impl AstVisitor for TypeDetailCollector<'_> {
        fn visit_generic_type(&mut self, _node: &AstGenericType) -> bool {
            self.generic_types += 1;
            true
        }

        fn visit_generic_type_pack(&mut self, _node: &AstGenericTypePack) -> bool {
            self.generic_type_packs += 1;
            true
        }

        fn visit_type(&mut self, _node: &AstTypeNode) -> bool {
            self.type_nodes += 1;
            true
        }

        fn visit_type_singleton_string(
            &mut self,
            node: &AstTypeNode,
            ty: &AstTypeSingletonString,
        ) -> bool {
            self.singleton_strings
                .push(self.arena.bytes(ty.value).to_vec());
            self.visit_type(node)
        }

        fn visit_type_pack(&mut self, _node: &AstTypePackNode) -> bool {
            self.type_packs += 1;
            true
        }
    }

    with_block(
        "type Alias<T = \"hi\\n\", U... = ...number> = { [string]: (T, U...) -> (\"ok\", U...) }\n",
        |arena, block| {
            let mut collector = TypeDetailCollector {
                arena,
                generic_types: 0,
                generic_type_packs: 0,
                singleton_strings: Vec::new(),
                type_nodes: 0,
                type_packs: 0,
            };
            ast_stat_block_visit(arena, block, &mut collector);
            assert_eq!(collector.generic_types, 1);
            assert_eq!(collector.generic_type_packs, 1);
            assert_eq!(
                collector.singleton_strings,
                vec![b"hi\n".to_vec(), b"ok".to_vec()]
            );
            assert!(collector.type_nodes >= 7);
            assert!(collector.type_packs >= 4);
        },
    );

    let mut allocator = Allocator::allocator();
    let mut names = AstNameTable::new();
    let parsed = Parser::parse_type_c_char_usize_ast_name_table_allocator_parse_options(
        "{ [string]: \"val\" | number? }",
        &mut names,
        &mut allocator,
        ParseOptions::default(),
    );
    assert!(parsed.errors.is_empty(), "errors: {:?}", parsed.errors);
    assert!(parsed.root.is_some());
    assert!(matches!(
        parsed.arena.type_node(parsed.root).map(|n| &n.kind),
        Some(AstTypeKind::Table(_))
    ));
}
