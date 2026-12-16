//! AST RTTI mechanism — the faithful Rust analog of Luau's
//! `AstRtti<T>::value` / `LUAU_RTTI(Class)` / `AstNode::is<T>()` / `as<T>()`.
//! Reference: `luau/Ast/include/Luau/Ast.h` (the `AstNode` base + the
//! `LUAU_RTTI` macro).
//!
//! In C++ every node carries a `const int classIndex` set at construction to a
//! per-type id, and `node->as<T>()` is `classIndex == T::ClassIndex() ?
//! static_cast<T*>(this) : nullptr`. The cast is sound because Luau nodes are
//! standard-layout single-inheritance, so the base subobject sits at offset 0.
//!
//! We reproduce that exactly: every node is `#[repr(C)]` with its parent as the
//! first field (`pub base: Parent`), so a `*mut AstNode` that actually points at
//! an `AstExprGroup` can be reinterpreted as `*mut AstExprGroup` once the class
//! index matches. The class index is a compile-time hash of the type name, so
//! each node file is self-contained (no shared mutable counter / central
//! registry to serialize against, unlike C++'s `++gAstRttiIndex`). The exact
//! integer is irrelevant — only that it is unique per type and stable — which
//! the `rtti_indices_unique` test enforces over the full node set.

use crate::records::ast_node::AstNode;

/// Stable per-type class index, the analog of `AstRtti<Class>::value`. FNV-1a
/// over the class name, folded to a positive `i32` so it can never collide with
/// a future "no class" sentinel (e.g. `-1`).
pub const fn ast_rtti_index(name: &str) -> i32 {
    let mut bytes = name.as_bytes();
    let mut hash: u32 = 0x811c_9dc5;
    while let Some((&byte, rest)) = bytes.split_first() {
        hash ^= byte as u32;
        hash = hash.wrapping_mul(0x0100_0193);
        bytes = rest;
    }
    (hash & 0x7fff_ffff) as i32
}

/// Implemented by every concrete AST node type — the analog of the
/// `LUAU_RTTI(Class)` macro, which expands to `static int ClassIndex()`.
///
/// A node `class X : Y` becomes `#[repr(C)] struct X { pub base: Y, ... }` plus
/// `impl AstNodeClass for X { const CLASS_INDEX: i32 = ast_rtti_index("X"); }`.
pub trait AstNodeClass {
    /// The node's RTTI id; mirrors `T::ClassIndex()`.
    const CLASS_INDEX: i32;
}

/// `node->is<T>()` — does this node have `T`'s dynamic type?
pub trait AstNodeRef {
    fn class_index(self) -> Option<i32>;
}

impl AstNodeRef for &AstNode {
    #[inline]
    fn class_index(self) -> Option<i32> {
        Some(self.class_index)
    }
}

impl AstNodeRef for *mut AstNode {
    #[inline]
    fn class_index(self) -> Option<i32> {
        if self.is_null() {
            None
        } else {
            unsafe { Some((*self).class_index) }
        }
    }
}

impl AstNodeRef for *const AstNode {
    #[inline]
    fn class_index(self) -> Option<i32> {
        if self.is_null() {
            None
        } else {
            unsafe { Some((*self).class_index) }
        }
    }
}

impl AstNodeRef for &crate::records::ast_type::AstType {
    #[inline]
    fn class_index(self) -> Option<i32> {
        Some(self.base.class_index)
    }
}

impl AstNodeRef for &crate::records::ast_expr::AstExpr {
    #[inline]
    fn class_index(self) -> Option<i32> {
        Some(self.base.class_index)
    }
}

impl AstNodeRef for &crate::records::ast_stat::AstStat {
    #[inline]
    fn class_index(self) -> Option<i32> {
        Some(self.base.class_index)
    }
}

impl AstNodeRef for &crate::records::ast_type_pack::AstTypePack {
    #[inline]
    fn class_index(self) -> Option<i32> {
        Some(self.base.class_index)
    }
}

#[inline]
pub fn ast_node_is<T: AstNodeClass>(node: impl AstNodeRef) -> bool {
    node.class_index() == Some(T::CLASS_INDEX)
}

/// `node->as<T>()` — downcast a base-node pointer to `*mut T`, or null when the
/// dynamic type does not match.
///
/// # Safety
/// `node` must be null or point to a live node whose first field is (transitively)
/// an `AstNode` — i.e. any of the generated `#[repr(C)]` node structs. This is the
/// same precondition as the C++ `static_cast<T*>(this)` it replaces.
#[inline]
pub unsafe fn ast_node_as<T: AstNodeClass>(node: *mut AstNode) -> *mut T {
    if !node.is_null() && (*node).class_index == T::CLASS_INDEX {
        node.cast::<T>()
    } else {
        core::ptr::null_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::ast_rtti_index;
    use alloc::collections::BTreeMap;
    use alloc::vec::Vec;

    /// The full set of `LUAU_RTTI(Class)` names in `Ast.h`. The C++
    /// guarantees uniqueness by construction (`++gAstRttiIndex`); our hash-based
    /// scheme must be checked. If a future node collides, add a salt to its name
    /// here and in its `impl AstNodeClass`.
    const RTTI_NAMES: &[&str] = &[
        "AstAttr",
        "AstGenericType",
        "AstGenericTypePack",
        "AstExprGroup",
        "AstExprConstantNil",
        "AstExprConstantBool",
        "AstExprConstantNumber",
        "AstExprConstantString",
        "AstExprLocal",
        "AstExprGlobal",
        "AstExprVarargs",
        "AstExprCall",
        "AstExprIndexName",
        "AstExprIndexExpr",
        "AstExprFunction",
        "AstExprTable",
        "AstExprUnary",
        "AstExprBinary",
        "AstExprTypeAssertion",
        "AstExprIfElse",
        "AstExprInterpString",
        "AstExprError",
        "AstStatBlock",
        "AstStatIf",
        "AstStatWhile",
        "AstStatRepeat",
        "AstStatBreak",
        "AstStatContinue",
        "AstStatReturn",
        "AstStatExpr",
        "AstStatLocal",
        "AstStatFor",
        "AstStatForIn",
        "AstStatAssign",
        "AstStatCompoundAssign",
        "AstStatFunction",
        "AstStatLocalFunction",
        "AstStatTypeAlias",
        "AstStatTypeFunction",
        "AstStatDeclareGlobal",
        "AstStatDeclareFunction",
        "AstStatDeclareExternType",
        "AstStatError",
        "AstTypeReference",
        "AstTypeTable",
        "AstTypeFunction",
        "AstTypeTypeof",
        "AstTypeOptional",
        "AstTypeUnion",
        "AstTypeIntersection",
        "AstTypeSingletonBool",
        "AstTypeSingletonString",
        "AstTypeGroup",
        "AstTypeError",
        "AstTypePackExplicit",
        "AstTypePackVariadic",
        "AstTypePackGeneric",
    ];

    #[test]
    fn rtti_indices_unique() {
        let mut seen: BTreeMap<i32, &str> = BTreeMap::new();
        let mut collisions: Vec<(&str, &str, i32)> = Vec::new();
        for &name in RTTI_NAMES {
            let idx = ast_rtti_index(name);
            if let Some(&prev) = seen.get(&idx) {
                collisions.push((prev, name, idx));
            } else {
                seen.insert(idx, name);
            }
        }
        assert!(
            collisions.is_empty(),
            "AST RTTI index collisions: {collisions:?}"
        );
    }

    #[test]
    fn rtti_index_is_stable_and_positive() {
        // Stability: the value is a pure function of the name.
        assert_eq!(
            ast_rtti_index("AstExprGroup"),
            ast_rtti_index("AstExprGroup")
        );
        // Positivity: leaves room for negative sentinels.
        assert!(ast_rtti_index("AstExprGroup") >= 0);
    }
}
