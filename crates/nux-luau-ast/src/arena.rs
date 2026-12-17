//! Typed AST arena, compact 4-byte node handles, and 8-byte arena slices.
//!
//! Replaces legacy raw-pointer bump allocations for migrated AST node families
//! (`AstAttr`, `AstLocal`, `AstType*`, `AstTypePack*`, `AstGenericType*`,
//! `AstTableIndexer`, `AstStat*`, `AstStatBlock`, and subsequent slices) with
//! safe, owned `Vec`-backed storage carried directly on
//! [`crate::records::parse_result::ParseResult`].
//!
//! - [`AttrId`], [`LocalId`], [`TypeId`], [`TypePackId`], [`GenericTypeId`],
//!   [`GenericTypePackId`], [`TableIndexerId`], [`StatId`], [`BlockId`], and
//!   side-pool handles are 4-byte `Copy` handles (`0` = empty sentinel, 1-based
//!   indexing into the owning [`AstArena`]).
//! - [`AstSlice<T>`] is an 8-byte `Copy`, `Drop`-free `(start, len)` span into
//!   the corresponding flat list vector on [`AstArena`].
//! - Allocation helpers are marked `#[inline(never)]` so recursive parser
//!   frames stay small on 2 MiB debug/WASM worker stacks.

use crate::enums::constant_number_parse_result::ConstantNumberParseResult;
use crate::enums::quote_style_ast::QuoteStyle;
use crate::records::ast_attr::AstAttr;
use crate::records::ast_declared_extern_type_property::AstDeclaredExternTypeProperty;
use crate::records::ast_expr::{AstExprKind, AstExprNode};
use crate::records::ast_expr_binary::{AstExprBinary, AstExprBinary_Op};
use crate::records::ast_expr_call::AstExprCall;
use crate::records::ast_expr_constant_bool::AstExprConstantBool;
use crate::records::ast_expr_constant_integer::AstExprConstantInteger;
use crate::records::ast_expr_constant_nil::AstExprConstantNil;
use crate::records::ast_expr_constant_number::AstExprConstantNumber;
use crate::records::ast_expr_constant_string::AstExprConstantString;
use crate::records::ast_expr_error::AstExprError;
use crate::records::ast_expr_function::AstExprFunction;
use crate::records::ast_expr_global::AstExprGlobal;
use crate::records::ast_expr_group::AstExprGroup;
use crate::records::ast_expr_if_else::AstExprIfElse;
use crate::records::ast_expr_index_expr::AstExprIndexExpr;
use crate::records::ast_expr_index_name::AstExprIndexName;
use crate::records::ast_expr_instantiate::AstExprInstantiate;
use crate::records::ast_expr_interp_string::AstExprInterpString;
use crate::records::ast_expr_local::AstExprLocal;
use crate::records::ast_expr_table::{self, AstExprTable};
use crate::records::ast_expr_type_assertion::AstExprTypeAssertion;
use crate::records::ast_expr_unary::{AstExprUnary, AstExprUnaryOp};
use crate::records::ast_expr_varargs::AstExprVarargs;
use crate::records::ast_generic_type::AstGenericType;
use crate::records::ast_generic_type_pack::AstGenericTypePack;
use crate::records::ast_local::AstLocal;
use crate::records::ast_name::AstName;
use crate::records::ast_stat::{AstStatKind, AstStatNode};
use crate::records::ast_stat_assign::AstStatAssign;
use crate::records::ast_stat_block::AstStatBlock;
use crate::records::ast_stat_break::AstStatBreak;
use crate::records::ast_stat_class::AstStatClass;
use crate::records::ast_stat_compound_assign::AstStatCompoundAssign;
use crate::records::ast_stat_continue::AstStatContinue;
use crate::records::ast_stat_declare_extern_type::AstStatDeclareExternType;
use crate::records::ast_stat_declare_function::AstStatDeclareFunction;
use crate::records::ast_stat_declare_global::AstStatDeclareGlobal;
use crate::records::ast_stat_error::AstStatError;
use crate::records::ast_stat_expr::AstStatExpr;
use crate::records::ast_stat_for::AstStatFor;
use crate::records::ast_stat_for_in::AstStatForIn;
use crate::records::ast_stat_function::AstStatFunction;
use crate::records::ast_stat_if::AstStatIf;
use crate::records::ast_stat_local::AstStatLocal;
use crate::records::ast_stat_local_function::AstStatLocalFunction;
use crate::records::ast_stat_repeat::AstStatRepeat;
use crate::records::ast_stat_return::AstStatReturn;
use crate::records::ast_stat_type_alias::AstStatTypeAlias;
use crate::records::ast_stat_type_function::AstStatTypeFunction;
use crate::records::ast_stat_while::AstStatWhile;
use crate::records::ast_table_indexer::AstTableIndexer;
use crate::records::ast_table_prop::AstTableProp;
use crate::records::ast_type::{AstTypeKind, AstTypeNode};
use crate::records::ast_type_error::AstTypeError;
use crate::records::ast_type_function::AstTypeFunction;
use crate::records::ast_type_group::AstTypeGroup;
use crate::records::ast_type_intersection::AstTypeIntersection;
use crate::records::ast_type_list::AstTypeList;
use crate::records::ast_type_optional::AstTypeOptional;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::ast_type_pack::{AstTypePackKind, AstTypePackNode};
use crate::records::ast_type_pack_explicit::AstTypePackExplicit;
use crate::records::ast_type_pack_generic::AstTypePackGeneric;
use crate::records::ast_type_pack_variadic::AstTypePackVariadic;
use crate::records::ast_type_reference::AstTypeReference;
use crate::records::ast_type_singleton_bool::AstTypeSingletonBool;
use crate::records::ast_type_singleton_string::AstTypeSingletonString;
use crate::records::ast_type_table::AstTypeTable;
use crate::records::ast_type_typeof::AstTypeTypeof;
use crate::records::ast_type_union::AstTypeUnion;
use crate::records::location::Location;
use crate::records::position::Position;
use crate::type_aliases::ast_argument_name::AstArgumentName;
use crate::type_aliases::ast_class_member::AstClassMember;
use alloc::vec::Vec;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::marker::PhantomData;
use nux_luau_common::records::dense_hash_table::DenseDefault;

macro_rules! define_arena_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[repr(transparent)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
        pub struct $name(u32);

        impl $name {
            pub const NONE: Self = Self(0);

            #[inline]
            pub const fn is_none(self) -> bool {
                self.0 == 0
            }

            #[inline]
            pub const fn is_some(self) -> bool {
                self.0 != 0
            }

            #[inline]
            pub const fn raw(self) -> u32 {
                self.0
            }

            #[inline]
            pub(crate) fn from_index(index: usize) -> Option<Self> {
                let one_based = index.checked_add(1)?;
                let raw = u32::try_from(one_based).ok()?;
                Some(Self(raw))
            }

            #[inline]
            pub(crate) fn index(self) -> Option<usize> {
                self.0.checked_sub(1).map(|idx| idx as usize)
            }
        }

        impl DenseDefault for $name {
            #[inline]
            fn dense_default() -> Self {
                Self::NONE
            }
        }
    };
}

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstAttr`] inside an [`AstArena`].
    ///
    /// `AttrId::NONE` (`0`) is the empty/absent sentinel. Valid entries use
    /// 1-based indices (`1..=u32::MAX`) into [`AstArena`].
    AttrId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstTypeNode`] inside an [`AstArena`].
    ///
    /// `TypeId::NONE` (`0`) is the empty/absent sentinel. Valid entries use
    /// 1-based indices (`1..=u32::MAX`) into [`AstArena`].
    TypeId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstTypeReference`] payload inside
    /// an [`AstArena`].
    ///
    /// `TypeReferenceId::NONE` (`0`) is the empty/absent sentinel. Valid
    /// entries use 1-based indices (`1..=u32::MAX`) into [`AstArena`].
    TypeReferenceId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstTypeFunction`] payload inside
    /// an [`AstArena`].
    ///
    /// `TypeFunctionId::NONE` (`0`) is the empty/absent sentinel. Valid entries
    /// use 1-based indices (`1..=u32::MAX`) into [`AstArena`].
    TypeFunctionId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstTypePackNode`] inside an [`AstArena`].
    ///
    /// `TypePackId::NONE` (`0`) is the empty/absent sentinel. Valid entries use
    /// 1-based indices (`1..=u32::MAX`) into [`AstArena`].
    TypePackId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstGenericType`] inside an [`AstArena`].
    ///
    /// `GenericTypeId::NONE` (`0`) is the empty/absent sentinel. Valid entries
    /// use 1-based indices (`1..=u32::MAX`) into [`AstArena`].
    GenericTypeId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstGenericTypePack`] inside an [`AstArena`].
    ///
    /// `GenericTypePackId::NONE` (`0`) is the empty/absent sentinel. Valid
    /// entries use 1-based indices (`1..=u32::MAX`) into [`AstArena`].
    GenericTypePackId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstTableIndexer`] inside an [`AstArena`].
    ///
    /// `TableIndexerId::NONE` (`0`) is the empty/absent sentinel. Valid entries
    /// use 1-based indices (`1..=u32::MAX`) into [`AstArena`].
    TableIndexerId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatNode`] inside an [`AstArena`].
    ///
    /// `StatId::NONE` (`0`) is the empty/absent sentinel. Valid entries use
    /// 1-based indices (`1..=u32::MAX`) into [`AstArena`].
    StatId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatBlock`] inside an [`AstArena`].
    ///
    /// `BlockId::NONE` (`0`) is the empty/absent sentinel. Valid entries use
    /// 1-based indices (`1..=u32::MAX`) into [`AstArena`].
    BlockId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatIf`] payload inside an [`AstArena`].
    StatIfId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatWhile`] payload inside an [`AstArena`].
    StatWhileId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatLocal`] payload inside an [`AstArena`].
    StatLocalId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatFor`] payload inside an [`AstArena`].
    StatForId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatForIn`] payload inside an [`AstArena`].
    StatForInId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatAssign`] payload inside an [`AstArena`].
    StatAssignId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatCompoundAssign`] payload inside an [`AstArena`].
    StatCompoundAssignId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatLocalFunction`] payload inside an [`AstArena`].
    StatLocalFunctionId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatTypeAlias`] payload inside an [`AstArena`].
    StatTypeAliasId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatTypeFunction`] payload inside an [`AstArena`].
    StatTypeFunctionId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatDeclareGlobal`] payload inside an [`AstArena`].
    StatDeclareGlobalId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatDeclareFunction`] payload inside an [`AstArena`].
    StatDeclareFunctionId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatDeclareExternType`] payload inside an [`AstArena`].
    StatDeclareExternTypeId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatClass`] payload inside an [`AstArena`].
    StatClassId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstStatError`] payload inside an [`AstArena`].
    StatErrorId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstExprNode`] inside an [`AstArena`].
    ///
    /// `ExprId::NONE` (`0`) is the empty/absent sentinel. Valid entries use
    /// 1-based indices (`1..=u32::MAX`) into [`AstArena`].
    ExprId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstExprCall`] payload inside an [`AstArena`].
    ExprCallId
);

define_arena_id!(
    /// Compact 4-byte handle identifying an [`AstExprIndexName`] payload inside an [`AstArena`].
    ExprIndexNameId
);

/// Compact 4-byte handle identifying an [`AstExprFunction`] inside an [`AstArena`].
///
/// `FuncId::NONE` (`0`) is the empty/absent sentinel. Valid arena entries use
/// 1-based indices in `1..u32::MAX`. `FuncId::SYNTHETIC_MAIN` (`u32::MAX`) is
/// reserved for the compiler's synthetic top-level `main` function and is never
/// allocated by [`AstArena::alloc_func`].
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct FuncId(u32);

impl FuncId {
    pub const NONE: Self = Self(0);
    pub const SYNTHETIC_MAIN: Self = Self(u32::MAX);

    #[inline]
    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub const fn is_some(self) -> bool {
        self.0 != 0
    }

    #[inline]
    pub const fn raw(self) -> u32 {
        self.0
    }

    #[inline]
    pub(crate) fn from_index(index: usize) -> Option<Self> {
        let one_based = index.checked_add(1)?;
        let raw = u32::try_from(one_based).ok()?;
        if raw == u32::MAX {
            return None;
        }
        Some(Self(raw))
    }

    #[inline]
    pub(crate) fn index(self) -> Option<usize> {
        if self.0 == 0 || self.0 == u32::MAX {
            return None;
        }
        self.0.checked_sub(1).map(|idx| idx as usize)
    }
}

impl DenseDefault for FuncId {
    #[inline]
    fn dense_default() -> Self {
        Self::NONE
    }
}

/// Compact 4-byte handle identifying an [`AstLocal`] inside an [`AstArena`].
///
/// `LocalId::NONE` (`0`) is the empty/absent sentinel. Valid arena entries use
/// 1-based indices in `1..u32::MAX`. `LocalId::SYNTHETIC_EXPORT` (`u32::MAX`)
/// is reserved for the compiler's synthetic module export-table local and is
/// never allocated by [`AstArena::alloc_local`].
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct LocalId(u32);

impl LocalId {
    pub const NONE: Self = Self(0);
    pub const SYNTHETIC_EXPORT: Self = Self(u32::MAX);

    #[inline]
    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub const fn is_some(self) -> bool {
        self.0 != 0
    }

    #[inline]
    pub const fn raw(self) -> u32 {
        self.0
    }

    #[inline]
    pub(crate) fn from_index(index: usize) -> Option<Self> {
        let one_based = index.checked_add(1)?;
        let raw = u32::try_from(one_based).ok()?;
        if raw == u32::MAX {
            return None;
        }
        Some(Self(raw))
    }

    #[inline]
    pub(crate) fn index(self) -> Option<usize> {
        if self.0 == 0 || self.0 == u32::MAX {
            return None;
        }
        self.0.checked_sub(1).map(|idx| idx as usize)
    }
}

impl DenseDefault for LocalId {
    #[inline]
    fn dense_default() -> Self {
        Self::NONE
    }
}

/// Compact 8-byte `Copy`, `Drop`-free slice handle referencing a contiguous
/// range of `T` elements stored in [`AstArena`].
#[repr(C)]
pub struct AstSlice<T> {
    pub start: u32,
    pub len: u32,
    _marker: PhantomData<T>,
}

impl<T> AstSlice<T> {
    pub const EMPTY: Self = Self {
        start: 0,
        len: 0,
        _marker: PhantomData,
    };

    #[inline]
    pub const fn new(start: u32, len: u32) -> Self {
        Self {
            start,
            len,
            _marker: PhantomData,
        }
    }

    #[inline]
    pub const fn len(self) -> usize {
        self.len as usize
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.len == 0
    }
}

impl<T> Clone for AstSlice<T> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for AstSlice<T> {}

impl<T> PartialEq for AstSlice<T> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.start == other.start && self.len == other.len
    }
}

impl<T> Eq for AstSlice<T> {}

impl<T> Hash for AstSlice<T> {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.start.hash(state);
        self.len.hash(state);
    }
}

impl<T> Default for AstSlice<T> {
    #[inline]
    fn default() -> Self {
        Self::EMPTY
    }
}

impl<T> fmt::Debug for AstSlice<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AstSlice")
            .field("start", &self.start)
            .field("len", &self.len)
            .finish()
    }
}

#[inline]
fn push_slice<T: Copy>(storage: &mut Vec<T>, items: &[T]) -> AstSlice<T> {
    if items.is_empty() {
        return AstSlice::EMPTY;
    }
    let start_usize = storage.len();
    let Some(end_usize) = start_usize.checked_add(items.len()) else {
        return AstSlice::EMPTY;
    };
    let (Ok(start), Ok(len), Ok(_end)) = (
        u32::try_from(start_usize),
        u32::try_from(items.len()),
        u32::try_from(end_usize),
    ) else {
        return AstSlice::EMPTY;
    };
    storage.extend_from_slice(items);
    AstSlice::new(start, len)
}

#[inline]
fn push_slice_clone<T: Clone>(storage: &mut Vec<T>, items: &[T]) -> AstSlice<T> {
    if items.is_empty() {
        return AstSlice::EMPTY;
    }
    let start_usize = storage.len();
    let Some(end_usize) = start_usize.checked_add(items.len()) else {
        return AstSlice::EMPTY;
    };
    let (Ok(start), Ok(len), Ok(_end)) = (
        u32::try_from(start_usize),
        u32::try_from(items.len()),
        u32::try_from(end_usize),
    ) else {
        return AstSlice::EMPTY;
    };
    storage.extend_from_slice(items);
    AstSlice::new(start, len)
}

#[inline]
fn get_slice<T>(storage: &[T], slice: AstSlice<T>) -> &[T] {
    if slice.len == 0 {
        return &[];
    }
    let start = slice.start as usize;
    let Some(end) = start.checked_add(slice.len as usize) else {
        return &[];
    };
    storage.get(start..end).unwrap_or(&[])
}

/// Owning typed arena storing migrated AST nodes and flat handle slices.
#[derive(Debug, Clone, Default)]
pub struct AstArena {
    attrs: Vec<AstAttr>,
    attr_lists: Vec<AttrId>,
    locals: Vec<AstLocal>,
    local_lists: Vec<LocalId>,
    types: Vec<AstTypeNode>,
    type_references: Vec<AstTypeReference>,
    type_functions: Vec<AstTypeFunction>,
    type_lists: Vec<TypeId>,
    type_packs: Vec<AstTypePackNode>,
    type_or_pack_lists: Vec<AstTypeOrPack>,
    generic_types: Vec<AstGenericType>,
    generic_type_lists: Vec<GenericTypeId>,
    generic_type_packs: Vec<AstGenericTypePack>,
    generic_type_pack_lists: Vec<GenericTypePackId>,
    table_props: Vec<AstTableProp>,
    table_indexers: Vec<AstTableIndexer>,
    opt_arg_names: Vec<Option<AstArgumentName>>,
    arg_names: Vec<AstArgumentName>,
    bytes: Vec<u8>,
    stats: Vec<AstStatNode>,
    stat_lists: Vec<StatId>,
    blocks: Vec<AstStatBlock>,
    stat_ifs: Vec<AstStatIf>,
    stat_whiles: Vec<AstStatWhile>,
    stat_locals: Vec<AstStatLocal>,
    stat_fors: Vec<AstStatFor>,
    stat_for_ins: Vec<AstStatForIn>,
    stat_assigns: Vec<AstStatAssign>,
    stat_compound_assigns: Vec<AstStatCompoundAssign>,
    stat_local_functions: Vec<AstStatLocalFunction>,
    stat_type_aliases: Vec<AstStatTypeAlias>,
    stat_type_functions: Vec<AstStatTypeFunction>,
    stat_declare_globals: Vec<AstStatDeclareGlobal>,
    stat_declare_functions: Vec<AstStatDeclareFunction>,
    stat_declare_extern_types: Vec<AstStatDeclareExternType>,
    stat_classes: Vec<AstStatClass>,
    stat_errors: Vec<AstStatError>,
    declared_extern_type_props: Vec<AstDeclaredExternTypeProperty>,
    class_members: Vec<AstClassMember>,
    exprs: Vec<AstExprNode>,
    expr_lists: Vec<ExprId>,
    expr_calls: Vec<AstExprCall>,
    expr_index_names: Vec<AstExprIndexName>,
    functions: Vec<AstExprFunction>,
    table_items: Vec<ast_expr_table::Item>,
    string_slices: Vec<AstSlice<u8>>,
}

impl AstArena {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    // ---- Attributes ----

    #[inline(never)]
    pub fn alloc_attr(&mut self, attr: AstAttr) -> AttrId {
        let Some(id) = AttrId::from_index(self.attrs.len()) else {
            return AttrId::NONE;
        };
        self.attrs.push(attr);
        id
    }

    #[inline(never)]
    pub fn alloc_attr_slice(&mut self, items: &[AttrId]) -> AstSlice<AttrId> {
        push_slice(&mut self.attr_lists, items)
    }

    #[inline]
    pub fn attr(&self, id: AttrId) -> Option<&AstAttr> {
        self.attrs.get(id.index()?)
    }

    #[inline]
    pub fn attr_mut(&mut self, id: AttrId) -> Option<&mut AstAttr> {
        self.attrs.get_mut(id.index()?)
    }

    #[inline]
    pub fn attrs(&self, slice: AstSlice<AttrId>) -> &[AttrId] {
        get_slice(&self.attr_lists, slice)
    }

    #[inline]
    pub fn attrs_len(&self) -> usize {
        self.attrs.len()
    }

    // ---- Locals ----

    #[inline(never)]
    pub fn alloc_local(&mut self, local: AstLocal) -> LocalId {
        let Some(id) = LocalId::from_index(self.locals.len()) else {
            return LocalId::NONE;
        };
        self.locals.push(local);
        id
    }

    #[inline(never)]
    pub fn alloc_local_slice(&mut self, items: &[LocalId]) -> AstSlice<LocalId> {
        push_slice(&mut self.local_lists, items)
    }

    #[inline]
    pub fn local(&self, id: LocalId) -> Option<&AstLocal> {
        self.locals.get(id.index()?)
    }

    #[inline]
    pub fn local_mut(&mut self, id: LocalId) -> Option<&mut AstLocal> {
        self.locals.get_mut(id.index()?)
    }

    #[inline]
    pub fn locals(&self, slice: AstSlice<LocalId>) -> &[LocalId] {
        get_slice(&self.local_lists, slice)
    }

    #[inline]
    pub fn locals_len(&self) -> usize {
        self.locals.len()
    }

    // ---- Types ----

    #[inline(never)]
    pub fn alloc_type(&mut self, node: AstTypeNode) -> TypeId {
        let Some(id) = TypeId::from_index(self.types.len()) else {
            return TypeId::NONE;
        };
        self.types.push(node);
        id
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn alloc_type_reference(
        &mut self,
        location: Location,
        prefix: Option<AstName>,
        name: AstName,
        prefix_location: Option<Location>,
        name_location: Location,
        has_parameter_list: bool,
        parameters: AstSlice<AstTypeOrPack>,
        prefix_local: LocalId,
    ) -> TypeId {
        let Some(type_id) = TypeId::from_index(self.types.len()) else {
            return TypeId::NONE;
        };
        let Some(ref_id) = TypeReferenceId::from_index(self.type_references.len()) else {
            return TypeId::NONE;
        };
        self.type_references.push(AstTypeReference::new(
            prefix,
            name,
            prefix_location,
            name_location,
            has_parameter_list,
            parameters,
            prefix_local,
        ));
        self.types
            .push(AstTypeNode::new(location, AstTypeKind::Reference(ref_id)));
        type_id
    }

    #[inline(never)]
    pub fn alloc_type_table(
        &mut self,
        location: Location,
        props: AstSlice<AstTableProp>,
        indexer: TableIndexerId,
    ) -> TypeId {
        self.alloc_type(AstTypeNode::new(
            location,
            AstTypeKind::Table(AstTypeTable::new(props, indexer)),
        ))
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn alloc_type_function(
        &mut self,
        location: Location,
        attributes: AstSlice<AttrId>,
        generics: AstSlice<GenericTypeId>,
        generic_packs: AstSlice<GenericTypePackId>,
        arg_types: AstTypeList,
        arg_names: AstSlice<Option<AstArgumentName>>,
        return_types: TypePackId,
    ) -> TypeId {
        let Some(type_id) = TypeId::from_index(self.types.len()) else {
            return TypeId::NONE;
        };
        let Some(fn_id) = TypeFunctionId::from_index(self.type_functions.len()) else {
            return TypeId::NONE;
        };
        self.type_functions.push(AstTypeFunction::new(
            attributes,
            generics,
            generic_packs,
            arg_types,
            arg_names,
            return_types,
        ));
        self.types
            .push(AstTypeNode::new(location, AstTypeKind::Function(fn_id)));
        type_id
    }

    #[inline(never)]
    pub fn alloc_type_typeof(&mut self, location: Location, expr: ExprId) -> TypeId {
        self.alloc_type(AstTypeNode::new(
            location,
            AstTypeKind::Typeof(AstTypeTypeof::new(expr)),
        ))
    }

    #[inline(never)]
    pub fn alloc_type_optional(&mut self, location: Location) -> TypeId {
        self.alloc_type(AstTypeNode::new(
            location,
            AstTypeKind::Optional(AstTypeOptional::new()),
        ))
    }

    #[inline(never)]
    pub fn alloc_type_union(&mut self, location: Location, types: AstSlice<TypeId>) -> TypeId {
        self.alloc_type(AstTypeNode::new(
            location,
            AstTypeKind::Union(AstTypeUnion::new(types)),
        ))
    }

    #[inline(never)]
    pub fn alloc_type_intersection(
        &mut self,
        location: Location,
        types: AstSlice<TypeId>,
    ) -> TypeId {
        self.alloc_type(AstTypeNode::new(
            location,
            AstTypeKind::Intersection(AstTypeIntersection::new(types)),
        ))
    }

    #[inline(never)]
    pub fn alloc_type_singleton_bool(&mut self, location: Location, value: bool) -> TypeId {
        self.alloc_type(AstTypeNode::new(
            location,
            AstTypeKind::SingletonBool(AstTypeSingletonBool::new(value)),
        ))
    }

    #[inline(never)]
    pub fn alloc_type_singleton_string(
        &mut self,
        location: Location,
        value: AstSlice<u8>,
    ) -> TypeId {
        self.alloc_type(AstTypeNode::new(
            location,
            AstTypeKind::SingletonString(AstTypeSingletonString::new(value)),
        ))
    }

    #[inline(never)]
    pub fn alloc_type_group(&mut self, location: Location, type_: TypeId) -> TypeId {
        self.alloc_type(AstTypeNode::new(
            location,
            AstTypeKind::Group(AstTypeGroup::new(type_)),
        ))
    }

    #[inline(never)]
    pub fn alloc_type_error(
        &mut self,
        location: Location,
        types: AstSlice<TypeId>,
        is_missing: bool,
        message_index: u32,
    ) -> TypeId {
        self.alloc_type(AstTypeNode::new(
            location,
            AstTypeKind::Error(AstTypeError::new(types, is_missing, message_index)),
        ))
    }

    #[inline(never)]
    pub fn alloc_type_slice(&mut self, items: &[TypeId]) -> AstSlice<TypeId> {
        push_slice(&mut self.type_lists, items)
    }

    #[inline]
    pub fn type_node(&self, id: TypeId) -> Option<&AstTypeNode> {
        self.types.get(id.index()?)
    }

    #[inline]
    pub fn type_node_mut(&mut self, id: TypeId) -> Option<&mut AstTypeNode> {
        self.types.get_mut(id.index()?)
    }

    #[inline]
    pub fn type_reference(&self, id: TypeReferenceId) -> Option<&AstTypeReference> {
        self.type_references.get(id.index()?)
    }

    #[inline]
    pub fn type_function(&self, id: TypeFunctionId) -> Option<&AstTypeFunction> {
        self.type_functions.get(id.index()?)
    }

    #[inline]
    pub fn type_location(&self, id: TypeId) -> Location {
        self.type_node(id)
            .map_or(Location::default(), |node| node.location)
    }

    #[inline]
    pub fn types(&self, slice: AstSlice<TypeId>) -> &[TypeId] {
        get_slice(&self.type_lists, slice)
    }

    #[inline]
    pub fn types_len(&self) -> usize {
        self.types.len()
    }

    // ---- Type packs ----

    #[inline(never)]
    pub fn alloc_type_pack(&mut self, node: AstTypePackNode) -> TypePackId {
        let Some(id) = TypePackId::from_index(self.type_packs.len()) else {
            return TypePackId::NONE;
        };
        self.type_packs.push(node);
        id
    }

    #[inline(never)]
    pub fn alloc_type_pack_explicit(
        &mut self,
        location: Location,
        type_list: AstTypeList,
    ) -> TypePackId {
        self.alloc_type_pack(AstTypePackNode::new(
            location,
            AstTypePackKind::Explicit(AstTypePackExplicit::new(type_list)),
        ))
    }

    #[inline(never)]
    pub fn alloc_type_pack_variadic(
        &mut self,
        location: Location,
        variadic_type: TypeId,
    ) -> TypePackId {
        self.alloc_type_pack(AstTypePackNode::new(
            location,
            AstTypePackKind::Variadic(AstTypePackVariadic::new(variadic_type)),
        ))
    }

    #[inline(never)]
    pub fn alloc_type_pack_generic(
        &mut self,
        location: Location,
        generic_name: AstName,
    ) -> TypePackId {
        self.alloc_type_pack(AstTypePackNode::new(
            location,
            AstTypePackKind::Generic(AstTypePackGeneric::new(generic_name)),
        ))
    }

    #[inline]
    pub fn type_pack(&self, id: TypePackId) -> Option<&AstTypePackNode> {
        self.type_packs.get(id.index()?)
    }

    #[inline]
    pub fn type_pack_mut(&mut self, id: TypePackId) -> Option<&mut AstTypePackNode> {
        self.type_packs.get_mut(id.index()?)
    }

    #[inline]
    pub fn type_pack_location(&self, id: TypePackId) -> Location {
        self.type_pack(id)
            .map_or(Location::default(), |node| node.location)
    }

    #[inline]
    pub fn type_packs_len(&self) -> usize {
        self.type_packs.len()
    }

    // ---- Type-or-pack lists ----

    #[inline(never)]
    pub fn alloc_type_or_pack_slice(&mut self, items: &[AstTypeOrPack]) -> AstSlice<AstTypeOrPack> {
        push_slice(&mut self.type_or_pack_lists, items)
    }

    #[inline]
    pub fn type_or_packs(&self, slice: AstSlice<AstTypeOrPack>) -> &[AstTypeOrPack] {
        get_slice(&self.type_or_pack_lists, slice)
    }

    // ---- Generic types & generic type packs ----

    #[inline(never)]
    pub fn alloc_generic_type(&mut self, generic: AstGenericType) -> GenericTypeId {
        let Some(id) = GenericTypeId::from_index(self.generic_types.len()) else {
            return GenericTypeId::NONE;
        };
        self.generic_types.push(generic);
        id
    }

    #[inline(never)]
    pub fn alloc_generic_type_slice(&mut self, items: &[GenericTypeId]) -> AstSlice<GenericTypeId> {
        push_slice(&mut self.generic_type_lists, items)
    }

    #[inline]
    pub fn generic_type(&self, id: GenericTypeId) -> Option<&AstGenericType> {
        self.generic_types.get(id.index()?)
    }

    #[inline]
    pub fn generic_types(&self, slice: AstSlice<GenericTypeId>) -> &[GenericTypeId] {
        get_slice(&self.generic_type_lists, slice)
    }

    #[inline]
    pub fn generic_types_len(&self) -> usize {
        self.generic_types.len()
    }

    #[inline(never)]
    pub fn alloc_generic_type_pack(&mut self, generic: AstGenericTypePack) -> GenericTypePackId {
        let Some(id) = GenericTypePackId::from_index(self.generic_type_packs.len()) else {
            return GenericTypePackId::NONE;
        };
        self.generic_type_packs.push(generic);
        id
    }

    #[inline(never)]
    pub fn alloc_generic_type_pack_slice(
        &mut self,
        items: &[GenericTypePackId],
    ) -> AstSlice<GenericTypePackId> {
        push_slice(&mut self.generic_type_pack_lists, items)
    }

    #[inline]
    pub fn generic_type_pack(&self, id: GenericTypePackId) -> Option<&AstGenericTypePack> {
        self.generic_type_packs.get(id.index()?)
    }

    #[inline]
    pub fn generic_type_packs(&self, slice: AstSlice<GenericTypePackId>) -> &[GenericTypePackId] {
        get_slice(&self.generic_type_pack_lists, slice)
    }

    #[inline]
    pub fn generic_type_packs_len(&self) -> usize {
        self.generic_type_packs.len()
    }

    // ---- Table type properties & indexers ----

    #[inline(never)]
    pub fn alloc_table_prop_slice(&mut self, items: &[AstTableProp]) -> AstSlice<AstTableProp> {
        push_slice(&mut self.table_props, items)
    }

    #[inline]
    pub fn table_props(&self, slice: AstSlice<AstTableProp>) -> &[AstTableProp] {
        get_slice(&self.table_props, slice)
    }

    #[inline(never)]
    pub fn alloc_table_indexer(&mut self, indexer: AstTableIndexer) -> TableIndexerId {
        let Some(id) = TableIndexerId::from_index(self.table_indexers.len()) else {
            return TableIndexerId::NONE;
        };
        self.table_indexers.push(indexer);
        id
    }

    #[inline]
    pub fn table_indexer(&self, id: TableIndexerId) -> Option<&AstTableIndexer> {
        self.table_indexers.get(id.index()?)
    }

    // ---- Argument names ----

    #[inline(never)]
    pub fn alloc_opt_arg_name_slice(
        &mut self,
        items: &[Option<AstArgumentName>],
    ) -> AstSlice<Option<AstArgumentName>> {
        push_slice(&mut self.opt_arg_names, items)
    }

    #[inline]
    pub fn opt_arg_names(
        &self,
        slice: AstSlice<Option<AstArgumentName>>,
    ) -> &[Option<AstArgumentName>] {
        get_slice(&self.opt_arg_names, slice)
    }

    #[inline(never)]
    pub fn alloc_arg_name_slice(&mut self, items: &[AstArgumentName]) -> AstSlice<AstArgumentName> {
        push_slice(&mut self.arg_names, items)
    }

    #[inline]
    pub fn arg_names(&self, slice: AstSlice<AstArgumentName>) -> &[AstArgumentName] {
        get_slice(&self.arg_names, slice)
    }

    // ---- Owned raw byte slices (e.g. singleton string types) ----

    #[inline(never)]
    pub fn alloc_bytes(&mut self, data: &[u8]) -> AstSlice<u8> {
        push_slice(&mut self.bytes, data)
    }

    #[inline]
    pub fn bytes(&self, slice: AstSlice<u8>) -> &[u8] {
        get_slice(&self.bytes, slice)
    }

    #[inline]
    pub fn bytes_len(&self) -> usize {
        self.bytes.len()
    }

    // ---- Statements & blocks ----

    #[inline(never)]
    pub fn alloc_block(
        &mut self,
        location: Location,
        body: AstSlice<StatId>,
        has_end: bool,
    ) -> BlockId {
        let Some(id) = BlockId::from_index(self.blocks.len()) else {
            return BlockId::NONE;
        };
        self.blocks.push(AstStatBlock::new(location, body, has_end));
        id
    }

    #[inline]
    pub fn block(&self, id: BlockId) -> Option<&AstStatBlock> {
        self.blocks.get(id.index()?)
    }

    #[inline]
    pub fn block_mut(&mut self, id: BlockId) -> Option<&mut AstStatBlock> {
        self.blocks.get_mut(id.index()?)
    }

    #[inline]
    pub fn block_location(&self, id: BlockId) -> Location {
        self.block(id)
            .map_or(Location::default(), |block| block.location)
    }

    #[inline]
    pub fn blocks_len(&self) -> usize {
        self.blocks.len()
    }

    #[inline(never)]
    pub fn alloc_stat(&mut self, node: AstStatNode) -> StatId {
        let Some(id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        self.stats.push(node);
        id
    }

    #[inline(never)]
    pub fn alloc_stat_block(&mut self, location: Location, block: BlockId) -> StatId {
        self.alloc_stat(AstStatNode::new(location, AstStatKind::Block(block)))
    }

    #[inline(never)]
    pub fn alloc_stat_break(&mut self, location: Location) -> StatId {
        self.alloc_stat(AstStatNode::new(
            location,
            AstStatKind::Break(AstStatBreak::new()),
        ))
    }

    #[inline(never)]
    pub fn alloc_stat_continue(&mut self, location: Location) -> StatId {
        self.alloc_stat(AstStatNode::new(
            location,
            AstStatKind::Continue(AstStatContinue::new()),
        ))
    }

    #[inline(never)]
    pub fn alloc_stat_expr(&mut self, location: Location, expr: ExprId) -> StatId {
        self.alloc_stat(AstStatNode::new(
            location,
            AstStatKind::Expr(AstStatExpr::new(expr)),
        ))
    }

    #[inline(never)]
    pub fn alloc_stat_return(&mut self, location: Location, list: AstSlice<ExprId>) -> StatId {
        self.alloc_stat(AstStatNode::new(
            location,
            AstStatKind::Return(AstStatReturn::new(list)),
        ))
    }

    #[inline(never)]
    pub fn alloc_stat_function(
        &mut self,
        location: Location,
        name: ExprId,
        func: FuncId,
    ) -> StatId {
        self.alloc_stat(AstStatNode::new(
            location,
            AstStatKind::Function(AstStatFunction::new(name, func)),
        ))
    }

    #[inline(never)]
    pub fn alloc_stat_repeat(
        &mut self,
        location: Location,
        condition: ExprId,
        body: BlockId,
        has_until: bool,
    ) -> StatId {
        self.alloc_stat(AstStatNode::new(
            location,
            AstStatKind::Repeat(AstStatRepeat::new(condition, body, has_until)),
        ))
    }

    #[inline(never)]
    pub fn alloc_stat_if(
        &mut self,
        location: Location,
        condition: ExprId,
        thenbody: BlockId,
        elsebody: StatId,
        then_location: Option<Location>,
        else_location: Option<Location>,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(if_id) = StatIfId::from_index(self.stat_ifs.len()) else {
            return StatId::NONE;
        };
        self.stat_ifs.push(AstStatIf::new(
            condition,
            thenbody,
            elsebody,
            then_location,
            else_location,
        ));
        self.stats
            .push(AstStatNode::new(location, AstStatKind::If(if_id)));
        stat_id
    }

    #[inline(never)]
    pub fn alloc_stat_while(
        &mut self,
        location: Location,
        condition: ExprId,
        body: BlockId,
        has_do: bool,
        do_location: Location,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(while_id) = StatWhileId::from_index(self.stat_whiles.len()) else {
            return StatId::NONE;
        };
        self.stat_whiles
            .push(AstStatWhile::new(condition, body, has_do, do_location));
        self.stats
            .push(AstStatNode::new(location, AstStatKind::While(while_id)));
        stat_id
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn alloc_stat_local(
        &mut self,
        location: Location,
        vars: AstSlice<LocalId>,
        values: AstSlice<ExprId>,
        equals_sign_location: Option<Location>,
        is_const: bool,
        is_exported: bool,
        keyword_location: Option<Location>,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(local_id) = StatLocalId::from_index(self.stat_locals.len()) else {
            return StatId::NONE;
        };
        self.stat_locals.push(AstStatLocal::new(
            vars,
            values,
            equals_sign_location,
            is_const,
            is_exported,
            keyword_location,
        ));
        self.stats
            .push(AstStatNode::new(location, AstStatKind::Local(local_id)));
        stat_id
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn alloc_stat_for(
        &mut self,
        location: Location,
        var: LocalId,
        from: ExprId,
        to: ExprId,
        step: ExprId,
        body: BlockId,
        has_do: bool,
        do_location: Location,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(for_id) = StatForId::from_index(self.stat_fors.len()) else {
            return StatId::NONE;
        };
        self.stat_fors.push(AstStatFor::new(
            var,
            from,
            to,
            step,
            body,
            has_do,
            do_location,
        ));
        self.stats
            .push(AstStatNode::new(location, AstStatKind::For(for_id)));
        stat_id
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn alloc_stat_for_in(
        &mut self,
        location: Location,
        vars: AstSlice<LocalId>,
        values: AstSlice<ExprId>,
        body: BlockId,
        has_in: bool,
        in_location: Location,
        has_do: bool,
        do_location: Location,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(for_in_id) = StatForInId::from_index(self.stat_for_ins.len()) else {
            return StatId::NONE;
        };
        self.stat_for_ins.push(AstStatForIn::new(
            vars,
            values,
            body,
            has_in,
            in_location,
            has_do,
            do_location,
        ));
        self.stats
            .push(AstStatNode::new(location, AstStatKind::ForIn(for_in_id)));
        stat_id
    }

    #[inline(never)]
    pub fn alloc_stat_assign(
        &mut self,
        location: Location,
        vars: AstSlice<ExprId>,
        values: AstSlice<ExprId>,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(assign_id) = StatAssignId::from_index(self.stat_assigns.len()) else {
            return StatId::NONE;
        };
        self.stat_assigns.push(AstStatAssign::new(vars, values));
        self.stats
            .push(AstStatNode::new(location, AstStatKind::Assign(assign_id)));
        stat_id
    }

    #[inline(never)]
    pub fn alloc_stat_compound_assign(
        &mut self,
        location: Location,
        op: AstExprBinary_Op,
        var: ExprId,
        value: ExprId,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(assign_id) = StatCompoundAssignId::from_index(self.stat_compound_assigns.len())
        else {
            return StatId::NONE;
        };
        self.stat_compound_assigns
            .push(AstStatCompoundAssign::new(op, var, value));
        self.stats.push(AstStatNode::new(
            location,
            AstStatKind::CompoundAssign(assign_id),
        ));
        stat_id
    }

    #[inline(never)]
    pub fn alloc_stat_local_function(
        &mut self,
        location: Location,
        name: LocalId,
        func: FuncId,
        is_const: bool,
        const_keyword_begin: Position,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(fn_id) = StatLocalFunctionId::from_index(self.stat_local_functions.len()) else {
            return StatId::NONE;
        };
        self.stat_local_functions.push(AstStatLocalFunction::new(
            name,
            func,
            is_const,
            const_keyword_begin,
        ));
        self.stats.push(AstStatNode::new(
            location,
            AstStatKind::LocalFunction(fn_id),
        ));
        stat_id
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn alloc_stat_type_alias(
        &mut self,
        location: Location,
        name: AstName,
        name_location: Location,
        generics: AstSlice<GenericTypeId>,
        generic_packs: AstSlice<GenericTypePackId>,
        type_: TypeId,
        exported: bool,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(alias_id) = StatTypeAliasId::from_index(self.stat_type_aliases.len()) else {
            return StatId::NONE;
        };
        self.stat_type_aliases.push(AstStatTypeAlias::new_simple(
            name,
            name_location,
            generics,
            generic_packs,
            type_,
            exported,
        ));
        self.stats
            .push(AstStatNode::new(location, AstStatKind::TypeAlias(alias_id)));
        stat_id
    }

    #[inline(never)]
    pub fn alloc_stat_type_function(
        &mut self,
        location: Location,
        name: AstName,
        name_location: Location,
        body: FuncId,
        exported: bool,
        has_errors: bool,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(fn_id) = StatTypeFunctionId::from_index(self.stat_type_functions.len()) else {
            return StatId::NONE;
        };
        self.stat_type_functions.push(AstStatTypeFunction::new(
            name,
            name_location,
            body,
            exported,
            has_errors,
        ));
        self.stats
            .push(AstStatNode::new(location, AstStatKind::TypeFunction(fn_id)));
        stat_id
    }

    #[inline(never)]
    pub fn alloc_stat_declare_global(
        &mut self,
        location: Location,
        name: AstName,
        name_location: Location,
        type_: TypeId,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(decl_id) = StatDeclareGlobalId::from_index(self.stat_declare_globals.len()) else {
            return StatId::NONE;
        };
        self.stat_declare_globals
            .push(AstStatDeclareGlobal::new(name, name_location, type_));
        self.stats.push(AstStatNode::new(
            location,
            AstStatKind::DeclareGlobal(decl_id),
        ));
        stat_id
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn alloc_stat_declare_function(
        &mut self,
        location: Location,
        attributes: AstSlice<AttrId>,
        name: AstName,
        name_location: Location,
        generics: AstSlice<GenericTypeId>,
        generic_packs: AstSlice<GenericTypePackId>,
        params: AstTypeList,
        param_names: AstSlice<AstArgumentName>,
        vararg: bool,
        vararg_location: Location,
        ret_types: TypePackId,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(decl_id) = StatDeclareFunctionId::from_index(self.stat_declare_functions.len())
        else {
            return StatId::NONE;
        };
        self.stat_declare_functions
            .push(AstStatDeclareFunction::new(
                attributes,
                name,
                name_location,
                generics,
                generic_packs,
                params,
                param_names,
                vararg,
                vararg_location,
                ret_types,
            ));
        self.stats.push(AstStatNode::new(
            location,
            AstStatKind::DeclareFunction(decl_id),
        ));
        stat_id
    }

    #[inline(never)]
    pub fn alloc_stat_declare_extern_type(
        &mut self,
        location: Location,
        name: AstName,
        super_name: Option<AstName>,
        props: AstSlice<AstDeclaredExternTypeProperty>,
        indexer: TableIndexerId,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(decl_id) =
            StatDeclareExternTypeId::from_index(self.stat_declare_extern_types.len())
        else {
            return StatId::NONE;
        };
        self.stat_declare_extern_types
            .push(AstStatDeclareExternType::new(
                name, super_name, props, indexer,
            ));
        self.stats.push(AstStatNode::new(
            location,
            AstStatKind::DeclareExternType(decl_id),
        ));
        stat_id
    }

    #[inline(never)]
    pub fn alloc_stat_class(
        &mut self,
        location: Location,
        name: LocalId,
        super_: ExprId,
        members: AstSlice<AstClassMember>,
        exported: bool,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(class_id) = StatClassId::from_index(self.stat_classes.len()) else {
            return StatId::NONE;
        };
        self.stat_classes
            .push(AstStatClass::new(name, super_, members, exported));
        self.stats
            .push(AstStatNode::new(location, AstStatKind::Class(class_id)));
        stat_id
    }

    #[inline(never)]
    pub fn alloc_stat_error(
        &mut self,
        location: Location,
        expressions: AstSlice<ExprId>,
        statements: AstSlice<StatId>,
        message_index: u32,
    ) -> StatId {
        let Some(stat_id) = StatId::from_index(self.stats.len()) else {
            return StatId::NONE;
        };
        let Some(err_id) = StatErrorId::from_index(self.stat_errors.len()) else {
            return StatId::NONE;
        };
        self.stat_errors
            .push(AstStatError::new(expressions, statements, message_index));
        self.stats
            .push(AstStatNode::new(location, AstStatKind::Error(err_id)));
        stat_id
    }

    #[inline(never)]
    pub fn alloc_stat_slice(&mut self, items: &[StatId]) -> AstSlice<StatId> {
        push_slice(&mut self.stat_lists, items)
    }

    #[inline]
    pub fn stat(&self, id: StatId) -> Option<&AstStatNode> {
        self.stats.get(id.index()?)
    }

    #[inline]
    pub fn stat_mut(&mut self, id: StatId) -> Option<&mut AstStatNode> {
        self.stats.get_mut(id.index()?)
    }

    #[inline]
    pub fn stat_location(&self, id: StatId) -> Location {
        self.stat(id)
            .map_or(Location::default(), |node| node.location)
    }

    #[inline]
    pub fn stats(&self, slice: AstSlice<StatId>) -> &[StatId] {
        get_slice(&self.stat_lists, slice)
    }

    #[inline]
    pub fn stats_len(&self) -> usize {
        self.stats.len()
    }

    #[inline]
    pub fn stat_if(&self, id: StatIfId) -> Option<&AstStatIf> {
        self.stat_ifs.get(id.index()?)
    }

    #[inline]
    pub fn stat_while(&self, id: StatWhileId) -> Option<&AstStatWhile> {
        self.stat_whiles.get(id.index()?)
    }

    #[inline]
    pub fn stat_local(&self, id: StatLocalId) -> Option<&AstStatLocal> {
        self.stat_locals.get(id.index()?)
    }

    #[inline]
    pub fn stat_local_mut(&mut self, id: StatLocalId) -> Option<&mut AstStatLocal> {
        self.stat_locals.get_mut(id.index()?)
    }

    #[inline]
    pub fn stat_for(&self, id: StatForId) -> Option<&AstStatFor> {
        self.stat_fors.get(id.index()?)
    }

    #[inline]
    pub fn stat_for_in(&self, id: StatForInId) -> Option<&AstStatForIn> {
        self.stat_for_ins.get(id.index()?)
    }

    #[inline]
    pub fn stat_assign(&self, id: StatAssignId) -> Option<&AstStatAssign> {
        self.stat_assigns.get(id.index()?)
    }

    #[inline]
    pub fn stat_compound_assign(&self, id: StatCompoundAssignId) -> Option<&AstStatCompoundAssign> {
        self.stat_compound_assigns.get(id.index()?)
    }

    #[inline]
    pub fn stat_local_function(&self, id: StatLocalFunctionId) -> Option<&AstStatLocalFunction> {
        self.stat_local_functions.get(id.index()?)
    }

    #[inline]
    pub fn stat_type_alias(&self, id: StatTypeAliasId) -> Option<&AstStatTypeAlias> {
        self.stat_type_aliases.get(id.index()?)
    }

    #[inline]
    pub fn stat_type_function(&self, id: StatTypeFunctionId) -> Option<&AstStatTypeFunction> {
        self.stat_type_functions.get(id.index()?)
    }

    #[inline]
    pub fn stat_declare_global(&self, id: StatDeclareGlobalId) -> Option<&AstStatDeclareGlobal> {
        self.stat_declare_globals.get(id.index()?)
    }

    #[inline]
    pub fn stat_declare_function(
        &self,
        id: StatDeclareFunctionId,
    ) -> Option<&AstStatDeclareFunction> {
        self.stat_declare_functions.get(id.index()?)
    }

    #[inline]
    pub fn stat_declare_extern_type(
        &self,
        id: StatDeclareExternTypeId,
    ) -> Option<&AstStatDeclareExternType> {
        self.stat_declare_extern_types.get(id.index()?)
    }

    #[inline]
    pub fn stat_class(&self, id: StatClassId) -> Option<&AstStatClass> {
        self.stat_classes.get(id.index()?)
    }

    #[inline]
    pub fn stat_error(&self, id: StatErrorId) -> Option<&AstStatError> {
        self.stat_errors.get(id.index()?)
    }

    // ---- Declared extern type properties & class members ----

    #[inline(never)]
    pub fn alloc_declared_extern_type_prop_slice(
        &mut self,
        items: &[AstDeclaredExternTypeProperty],
    ) -> AstSlice<AstDeclaredExternTypeProperty> {
        push_slice(&mut self.declared_extern_type_props, items)
    }

    #[inline]
    pub fn declared_extern_type_props(
        &self,
        slice: AstSlice<AstDeclaredExternTypeProperty>,
    ) -> &[AstDeclaredExternTypeProperty] {
        get_slice(&self.declared_extern_type_props, slice)
    }

    #[inline(never)]
    pub fn alloc_class_member_slice(
        &mut self,
        items: &[AstClassMember],
    ) -> AstSlice<AstClassMember> {
        push_slice_clone(&mut self.class_members, items)
    }

    #[inline]
    pub fn class_members(&self, slice: AstSlice<AstClassMember>) -> &[AstClassMember] {
        get_slice(&self.class_members, slice)
    }

    // ---- Expressions & functions ----

    #[inline(never)]
    pub fn alloc_expr(&mut self, node: AstExprNode) -> ExprId {
        let Some(id) = ExprId::from_index(self.exprs.len()) else {
            return ExprId::NONE;
        };
        self.exprs.push(node);
        id
    }

    #[inline(never)]
    pub fn alloc_expr_group(&mut self, location: Location, expr: ExprId) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::Group(AstExprGroup::new(expr)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_constant_nil(&mut self, location: Location) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::ConstantNil(AstExprConstantNil::new()),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_constant_bool(&mut self, location: Location, value: bool) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::ConstantBool(AstExprConstantBool::new(value)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_constant_number(
        &mut self,
        location: Location,
        value: f64,
        parse_result: ConstantNumberParseResult,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::ConstantNumber(AstExprConstantNumber::new(value, parse_result)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_constant_integer(
        &mut self,
        location: Location,
        value: i64,
        parse_result: ConstantNumberParseResult,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::ConstantInteger(AstExprConstantInteger::new(value, parse_result)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_constant_string(
        &mut self,
        location: Location,
        value: AstSlice<u8>,
        quote_style: QuoteStyle,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::ConstantString(AstExprConstantString::new(value, quote_style)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_local(
        &mut self,
        location: Location,
        local: LocalId,
        upvalue: bool,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::Local(AstExprLocal::new(local, upvalue)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_global(&mut self, location: Location, name: AstName) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::Global(AstExprGlobal::new(name)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_varargs(&mut self, location: Location) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::Varargs(AstExprVarargs::new()),
        ))
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn alloc_expr_call(
        &mut self,
        location: Location,
        func: ExprId,
        args: AstSlice<ExprId>,
        self_: bool,
        type_arguments: AstSlice<AstTypeOrPack>,
        arg_location: Location,
    ) -> ExprId {
        let Some(expr_id) = ExprId::from_index(self.exprs.len()) else {
            return ExprId::NONE;
        };
        let Some(call_id) = ExprCallId::from_index(self.expr_calls.len()) else {
            return ExprId::NONE;
        };
        self.expr_calls.push(AstExprCall::new(
            func,
            args,
            self_,
            type_arguments,
            arg_location,
        ));
        self.exprs
            .push(AstExprNode::new(location, AstExprKind::Call(call_id)));
        expr_id
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn alloc_expr_index_name(
        &mut self,
        location: Location,
        expr: ExprId,
        index: AstName,
        index_location: Location,
        op_position: Position,
        op: core::ffi::c_char,
    ) -> ExprId {
        let Some(expr_id) = ExprId::from_index(self.exprs.len()) else {
            return ExprId::NONE;
        };
        let Some(idx_id) = ExprIndexNameId::from_index(self.expr_index_names.len()) else {
            return ExprId::NONE;
        };
        self.expr_index_names.push(AstExprIndexName::new(
            expr,
            index,
            index_location,
            op_position,
            op,
        ));
        self.exprs
            .push(AstExprNode::new(location, AstExprKind::IndexName(idx_id)));
        expr_id
    }

    #[inline(never)]
    pub fn alloc_expr_index_expr(
        &mut self,
        location: Location,
        expr: ExprId,
        index: ExprId,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::IndexExpr(AstExprIndexExpr::new(expr, index)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_function(&mut self, location: Location, func: FuncId) -> ExprId {
        self.alloc_expr(AstExprNode::new(location, AstExprKind::Function(func)))
    }

    #[inline(never)]
    pub fn alloc_expr_table(
        &mut self,
        location: Location,
        items: AstSlice<ast_expr_table::Item>,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::Table(AstExprTable::new(items)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_unary(
        &mut self,
        location: Location,
        op: AstExprUnaryOp,
        expr: ExprId,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::Unary(AstExprUnary::new(op, expr)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_binary(
        &mut self,
        location: Location,
        op: AstExprBinary_Op,
        left: ExprId,
        right: ExprId,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::Binary(AstExprBinary::new(op, left, right)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_type_assertion(
        &mut self,
        location: Location,
        expr: ExprId,
        annotation: TypeId,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::TypeAssertion(AstExprTypeAssertion::new(expr, annotation)),
        ))
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn alloc_expr_if_else(
        &mut self,
        location: Location,
        condition: ExprId,
        has_then: bool,
        true_expr: ExprId,
        has_else: bool,
        false_expr: ExprId,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::IfElse(AstExprIfElse::new(
                condition, has_then, true_expr, has_else, false_expr,
            )),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_interp_string(
        &mut self,
        location: Location,
        strings: AstSlice<AstSlice<u8>>,
        expressions: AstSlice<ExprId>,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::InterpString(AstExprInterpString::new(strings, expressions)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_instantiate(
        &mut self,
        location: Location,
        expr: ExprId,
        type_arguments: AstSlice<AstTypeOrPack>,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::Instantiate(AstExprInstantiate::new(expr, type_arguments)),
        ))
    }

    #[inline(never)]
    pub fn alloc_expr_error(
        &mut self,
        location: Location,
        expressions: AstSlice<ExprId>,
        message_index: u32,
    ) -> ExprId {
        self.alloc_expr(AstExprNode::new(
            location,
            AstExprKind::Error(AstExprError::new(expressions, message_index)),
        ))
    }

    #[inline(never)]
    pub fn alloc_func(&mut self, func: AstExprFunction) -> FuncId {
        let Some(id) = FuncId::from_index(self.functions.len()) else {
            return FuncId::NONE;
        };
        self.functions.push(func);
        id
    }

    #[inline(never)]
    pub fn alloc_expr_slice(&mut self, items: &[ExprId]) -> AstSlice<ExprId> {
        push_slice(&mut self.expr_lists, items)
    }

    #[inline(never)]
    pub fn alloc_table_item_slice(
        &mut self,
        items: &[ast_expr_table::Item],
    ) -> AstSlice<ast_expr_table::Item> {
        push_slice(&mut self.table_items, items)
    }

    #[inline(never)]
    pub fn alloc_string_slice(&mut self, items: &[AstSlice<u8>]) -> AstSlice<AstSlice<u8>> {
        push_slice(&mut self.string_slices, items)
    }

    #[inline]
    pub fn expr(&self, id: ExprId) -> Option<&AstExprNode> {
        self.exprs.get(id.index()?)
    }

    #[inline]
    pub fn expr_mut(&mut self, id: ExprId) -> Option<&mut AstExprNode> {
        self.exprs.get_mut(id.index()?)
    }

    #[inline]
    pub fn expr_location(&self, id: ExprId) -> Location {
        self.expr(id)
            .map_or(Location::default(), |node| node.location)
    }

    #[inline]
    pub fn exprs(&self, slice: AstSlice<ExprId>) -> &[ExprId] {
        get_slice(&self.expr_lists, slice)
    }

    #[inline]
    pub fn exprs_len(&self) -> usize {
        self.exprs.len()
    }

    #[inline]
    pub fn expr_call(&self, id: ExprCallId) -> Option<&AstExprCall> {
        self.expr_calls.get(id.index()?)
    }

    #[inline]
    pub fn expr_call_mut(&mut self, id: ExprCallId) -> Option<&mut AstExprCall> {
        self.expr_calls.get_mut(id.index()?)
    }

    #[inline]
    pub fn expr_index_name(&self, id: ExprIndexNameId) -> Option<&AstExprIndexName> {
        self.expr_index_names.get(id.index()?)
    }

    #[inline]
    pub fn func(&self, id: FuncId) -> Option<&AstExprFunction> {
        self.functions.get(id.index()?)
    }

    #[inline]
    pub fn func_mut(&mut self, id: FuncId) -> Option<&mut AstExprFunction> {
        self.functions.get_mut(id.index()?)
    }

    #[inline]
    pub fn func_location(&self, id: FuncId) -> Location {
        self.func(id)
            .map_or(Location::default(), |func| func.location)
    }

    #[inline]
    pub fn funcs_len(&self) -> usize {
        self.functions.len()
    }

    #[inline]
    pub fn table_items(&self, slice: AstSlice<ast_expr_table::Item>) -> &[ast_expr_table::Item] {
        get_slice(&self.table_items, slice)
    }

    #[inline]
    pub fn string_slices(&self, slice: AstSlice<AstSlice<u8>>) -> &[AstSlice<u8>] {
        get_slice(&self.string_slices, slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enums::ast_table_access::AstTableAccess;
    use crate::records::ast_attr::AstAttrType;
    use crate::records::ast_name::AstName;
    use crate::records::location::Location;
    use crate::records::position::Position;
    use nux_luau_common::records::dense_hash_map::DenseHashMap;

    #[test]
    fn arena_handle_and_slice_sizes_and_sentinels() {
        assert_eq!(core::mem::size_of::<AttrId>(), 4);
        assert_eq!(core::mem::size_of::<LocalId>(), 4);
        assert_eq!(core::mem::size_of::<TypeId>(), 4);
        assert_eq!(core::mem::size_of::<TypeReferenceId>(), 4);
        assert_eq!(core::mem::size_of::<TypeFunctionId>(), 4);
        assert_eq!(core::mem::size_of::<TypePackId>(), 4);
        assert_eq!(core::mem::size_of::<GenericTypeId>(), 4);
        assert_eq!(core::mem::size_of::<GenericTypePackId>(), 4);
        assert_eq!(core::mem::size_of::<TableIndexerId>(), 4);
        assert_eq!(core::mem::size_of::<StatId>(), 4);
        assert_eq!(core::mem::size_of::<BlockId>(), 4);
        assert_eq!(core::mem::size_of::<ExprId>(), 4);
        assert_eq!(core::mem::size_of::<ExprCallId>(), 4);
        assert_eq!(core::mem::size_of::<ExprIndexNameId>(), 4);
        assert_eq!(core::mem::size_of::<FuncId>(), 4);
        assert!(!core::mem::needs_drop::<AstTypeNode>());
        assert!(!core::mem::needs_drop::<AstTypePackNode>());
        assert!(!core::mem::needs_drop::<AstStatNode>());
        assert!(!core::mem::needs_drop::<AstStatBlock>());
        assert!(!core::mem::needs_drop::<AstExprNode>());
        assert!(!core::mem::needs_drop::<AstExprFunction>());
        assert!(!core::mem::needs_drop::<AstExprCall>());
        assert!(!core::mem::needs_drop::<AstExprIndexName>());
        assert_eq!(core::mem::size_of::<AstSlice<AttrId>>(), 8);
        assert_eq!(core::mem::size_of::<AstSlice<LocalId>>(), 8);
        assert_eq!(core::mem::size_of::<AstSlice<TypeId>>(), 8);
        assert_eq!(core::mem::size_of::<AstSlice<StatId>>(), 8);
        assert_eq!(core::mem::size_of::<AstSlice<ExprId>>(), 8);
        assert_eq!(core::mem::size_of::<AstTypeOrPack>(), 8);
        assert_eq!(core::mem::size_of::<AstTypeList>(), 12);
        assert!(
            core::mem::size_of::<AstTypeNode>() <= 64,
            "AstTypeNode grew unexpectedly: {} bytes",
            core::mem::size_of::<AstTypeNode>()
        );
        assert!(
            core::mem::size_of::<AstTypePackNode>() <= 32,
            "AstTypePackNode grew unexpectedly: {} bytes",
            core::mem::size_of::<AstTypePackNode>()
        );
        assert!(
            core::mem::size_of::<AstStatNode>() <= 48,
            "AstStatNode grew unexpectedly: {} bytes",
            core::mem::size_of::<AstStatNode>()
        );
        assert!(
            core::mem::size_of::<AstStatBlock>() <= 32,
            "AstStatBlock grew unexpectedly: {} bytes",
            core::mem::size_of::<AstStatBlock>()
        );
        assert!(
            core::mem::size_of::<AstExprNode>() <= 48,
            "AstExprNode grew unexpectedly: {} bytes",
            core::mem::size_of::<AstExprNode>()
        );

        assert!(AttrId::NONE.is_none());
        assert!(!AttrId::NONE.is_some());
        assert_eq!(AttrId::default(), AttrId::NONE);
        assert_eq!(AttrId::dense_default(), AttrId::NONE);
        assert_eq!(AttrId::NONE.index(), None);

        assert!(LocalId::NONE.is_none());
        assert!(!LocalId::NONE.is_some());
        assert_eq!(LocalId::default(), LocalId::NONE);
        assert_eq!(LocalId::dense_default(), LocalId::NONE);
        assert_eq!(LocalId::NONE.index(), None);
        assert!(LocalId::SYNTHETIC_EXPORT.is_some());
        assert_eq!(LocalId::SYNTHETIC_EXPORT.index(), None);
        assert_eq!(LocalId::from_index((u32::MAX - 1) as usize), None);
        assert_eq!(AttrId::from_index(u32::MAX as usize), None);

        assert!(TypeId::NONE.is_none());
        assert_eq!(TypeId::default(), TypeId::NONE);
        assert_eq!(TypeId::dense_default(), TypeId::NONE);
        assert!(TypePackId::NONE.is_none());
        assert_eq!(TypePackId::default(), TypePackId::NONE);
        assert_eq!(TypePackId::dense_default(), TypePackId::NONE);
        assert!(GenericTypeId::NONE.is_none());
        assert!(GenericTypePackId::NONE.is_none());
        assert!(TableIndexerId::NONE.is_none());
        assert!(StatId::NONE.is_none());
        assert_eq!(StatId::default(), StatId::NONE);
        assert_eq!(StatId::dense_default(), StatId::NONE);
        assert!(BlockId::NONE.is_none());
        assert_eq!(BlockId::default(), BlockId::NONE);
        assert_eq!(BlockId::dense_default(), BlockId::NONE);
        assert!(ExprId::NONE.is_none());
        assert_eq!(ExprId::default(), ExprId::NONE);
        assert_eq!(ExprId::dense_default(), ExprId::NONE);
        assert!(ExprCallId::NONE.is_none());
        assert!(ExprIndexNameId::NONE.is_none());
        assert!(FuncId::NONE.is_none());
        assert_eq!(FuncId::default(), FuncId::NONE);
        assert_eq!(FuncId::dense_default(), FuncId::NONE);
        assert_eq!(FuncId::NONE.index(), None);
        assert!(FuncId::SYNTHETIC_MAIN.is_some());
        assert_eq!(FuncId::SYNTHETIC_MAIN.index(), None);
        assert_eq!(FuncId::from_index((u32::MAX - 1) as usize), None);
    }

    #[test]
    fn arena_alloc_lookup_slice_and_dense_hash_map_roundtrip() {
        let mut arena = AstArena::new();
        assert!(arena.attr(AttrId::NONE).is_none());
        assert!(arena.local(LocalId::NONE).is_none());
        assert!(arena.local(LocalId::SYNTHETIC_EXPORT).is_none());
        assert!(arena.type_node(TypeId::NONE).is_none());
        assert!(arena.type_reference(TypeReferenceId::NONE).is_none());
        assert!(arena.type_function(TypeFunctionId::NONE).is_none());
        assert!(arena.type_pack(TypePackId::NONE).is_none());
        assert!(arena.generic_type(GenericTypeId::NONE).is_none());
        assert!(arena.generic_type_pack(GenericTypePackId::NONE).is_none());
        assert!(arena.table_indexer(TableIndexerId::NONE).is_none());
        assert!(arena.attrs(AstSlice::EMPTY).is_empty());
        assert!(arena.locals(AstSlice::EMPTY).is_empty());
        assert!(arena.types(AstSlice::EMPTY).is_empty());
        assert!(arena.bytes(AstSlice::EMPTY).is_empty());
        // Out-of-bounds or overflowing slices return empty without panicking.
        assert!(arena.attrs(AstSlice::new(u32::MAX, u32::MAX)).is_empty());
        assert!(arena.locals(AstSlice::new(100, 5)).is_empty());
        assert!(arena.types(AstSlice::new(u32::MAX, 2)).is_empty());

        let a1 = arena.alloc_attr(
            AstAttr::ast_attr_location_type_item_ast_array_ast_expr_ast_name(
                Location::default(),
                AstAttrType::Native,
                AstSlice::EMPTY,
                AstName::NONE,
            ),
        );
        let a2 = arena.alloc_attr(
            AstAttr::ast_attr_location_type_item_ast_array_ast_expr_ast_name(
                Location::default(),
                AstAttrType::Checked,
                AstSlice::EMPTY,
                AstName::NONE,
            ),
        );
        assert!(a1.is_some());
        assert!(a2.is_some());
        assert_ne!(a1, a2);
        assert_eq!(arena.attr(a1).map(|a| a.r#type), Some(AstAttrType::Native));
        assert_eq!(arena.attr(a2).map(|a| a.r#type), Some(AstAttrType::Checked));
        assert_eq!(arena.attrs_len(), 2);

        let attr_slice = arena.alloc_attr_slice(&[a1, a2]);
        assert_eq!(attr_slice.len(), 2);
        assert!(!attr_slice.is_empty());
        assert_eq!(arena.attrs(attr_slice), &[a1, a2]);

        let loc1 = Location::new(Position::new(1, 2), Position::new(1, 8));
        let str_bytes = arena.alloc_bytes(b"hello");
        assert_eq!(arena.bytes(str_bytes), b"hello");
        let t1 = arena.alloc_type_singleton_string(loc1, str_bytes);
        let t2 = arena.alloc_type_singleton_bool(Location::default(), true);
        let t_ref = arena.alloc_type_reference(
            loc1,
            None,
            AstName::NONE,
            None,
            loc1,
            false,
            AstSlice::EMPTY,
            LocalId::NONE,
        );
        assert!(t1.is_some());
        assert!(t2.is_some());
        assert!(t_ref.is_some());
        assert_eq!(arena.type_location(t1), loc1);
        assert_eq!(arena.type_location(t_ref), loc1);
        assert!(matches!(
            arena.type_node(t_ref).map(|n| n.kind),
            Some(AstTypeKind::Reference(ref_id)) if arena.type_reference(ref_id).is_some()
        ));
        assert_eq!(arena.types_len(), 3);
        let type_slice = arena.alloc_type_slice(&[t1, t2]);
        assert_eq!(arena.types(type_slice), &[t1, t2]);

        let p1 = arena.alloc_type_pack_explicit(
            loc1,
            AstTypeList {
                types: type_slice,
                tail_type: TypePackId::NONE,
            },
        );
        assert!(p1.is_some());
        assert_eq!(arena.type_pack_location(p1), loc1);
        assert_eq!(arena.type_packs_len(), 1);

        let top_slice =
            arena.alloc_type_or_pack_slice(&[AstTypeOrPack::Type(t1), AstTypeOrPack::Pack(p1)]);
        assert_eq!(
            arena.type_or_packs(top_slice),
            &[AstTypeOrPack::Type(t1), AstTypeOrPack::Pack(p1)]
        );

        let gt1 = arena.alloc_generic_type(AstGenericType::new(loc1, AstName::NONE, t1));
        let gtp1 = arena.alloc_generic_type_pack(AstGenericTypePack::new(loc1, AstName::NONE, p1));
        assert_eq!(arena.generic_type(gt1).map(|g| g.default_value), Some(t1));
        assert_eq!(
            arena.generic_type_pack(gtp1).map(|g| g.default_value),
            Some(p1)
        );
        assert_eq!(arena.generic_types_len(), 1);
        assert_eq!(arena.generic_type_packs_len(), 1);

        let idx = arena.alloc_table_indexer(AstTableIndexer {
            index_type: t1,
            result_type: t2,
            location: loc1,
            access: AstTableAccess::Read,
            access_location: Some(loc1),
        });
        assert_eq!(arena.table_indexer(idx).map(|i| i.result_type), Some(t2));

        let l1 = arena.alloc_local(AstLocal::new(
            AstName::NONE,
            Location::default(),
            LocalId::NONE,
            0,
            0,
            t1,
            false,
        ));
        let l2 = arena.alloc_local(AstLocal::new(
            AstName::NONE,
            Location::default(),
            l1,
            1,
            2,
            TypeId::NONE,
            true,
        ));
        assert!(l1.is_some());
        assert!(l2.is_some());
        assert_eq!(arena.local(l1).map(|l| l.annotation), Some(t1));
        assert_eq!(arena.local(l2).map(|l| l.shadow), Some(l1));
        assert_eq!(arena.locals_len(), 2);

        if let Some(local) = arena.local_mut(l1) {
            local.is_exported = true;
        }
        assert_eq!(arena.local(l1).map(|l| l.is_exported), Some(true));

        let local_slice = arena.alloc_local_slice(&[l1, l2]);
        assert_eq!(local_slice.len(), 2);
        assert_eq!(arena.locals(local_slice), &[l1, l2]);

        let mut map: DenseHashMap<LocalId, u32> = DenseHashMap::new(LocalId::NONE);
        map.set(l1, 10);
        map.set(l2, 20);
        map.set(LocalId::SYNTHETIC_EXPORT, 99);
        assert_eq!(map.find(&l1), Some(&10));
        assert_eq!(map.find(&l2), Some(&20));
        assert_eq!(map.find(&LocalId::SYNTHETIC_EXPORT), Some(&99));

        let mut type_map: DenseHashMap<TypeId, u32> = DenseHashMap::new(TypeId::NONE);
        type_map.set(t1, 7);
        assert_eq!(type_map.find(&t1), Some(&7));

        assert!(arena.stat(StatId::NONE).is_none());
        assert!(arena.block(BlockId::NONE).is_none());
        assert!(arena.stats(AstSlice::EMPTY).is_empty());
        assert!(arena.stats(AstSlice::new(u32::MAX, 2)).is_empty());

        let s_break = arena.alloc_stat_break(loc1);
        let s_cont = arena.alloc_stat_continue(loc1);
        let body_slice = arena.alloc_stat_slice(&[s_break, s_cont]);
        let blk = arena.alloc_block(loc1, body_slice, true);
        let s_blk = arena.alloc_stat_block(loc1, blk);
        assert!(s_break.is_some());
        assert!(blk.is_some());
        assert_eq!(arena.stat_location(s_break), loc1);
        assert_eq!(arena.block_location(blk), loc1);
        assert_eq!(arena.stats(body_slice), &[s_break, s_cont]);
        assert!(matches!(
            arena.stat(s_blk).map(|s| s.kind),
            Some(AstStatKind::Block(id)) if id == blk
        ));
        assert_eq!(arena.stats_len(), 3);
        assert_eq!(arena.blocks_len(), 1);

        assert!(arena.expr(ExprId::NONE).is_none());
        assert!(arena.expr_call(ExprCallId::NONE).is_none());
        assert!(arena.expr_index_name(ExprIndexNameId::NONE).is_none());
        assert!(arena.func(FuncId::NONE).is_none());
        assert!(arena.func(FuncId::SYNTHETIC_MAIN).is_none());
        assert!(arena.exprs(AstSlice::EMPTY).is_empty());
        assert!(arena.exprs(AstSlice::new(u32::MAX, 2)).is_empty());

        let e_nil = arena.alloc_expr_constant_nil(loc1);
        let e_bool = arena.alloc_expr_constant_bool(loc1, true);
        let expr_slice = arena.alloc_expr_slice(&[e_nil, e_bool]);
        let f1 = arena.alloc_func(AstExprFunction::new(
            loc1,
            AstSlice::EMPTY,
            AstSlice::EMPTY,
            AstSlice::EMPTY,
            LocalId::NONE,
            AstSlice::EMPTY,
            false,
            Location::default(),
            blk,
            0,
            AstName::NONE,
            TypePackId::NONE,
            TypePackId::NONE,
            None,
        ));
        let e_fn = arena.alloc_expr_function(loc1, f1);
        assert!(e_nil.is_some());
        assert!(f1.is_some());
        assert_eq!(arena.expr_location(e_nil), loc1);
        assert_eq!(arena.func_location(f1), loc1);
        assert_eq!(arena.exprs(expr_slice), &[e_nil, e_bool]);
        assert!(matches!(
            arena.expr(e_fn).map(|e| e.kind),
            Some(AstExprKind::Function(id)) if id == f1
        ));
        assert_eq!(arena.exprs_len(), 3);
        assert_eq!(arena.funcs_len(), 1);

        let mut expr_map: DenseHashMap<ExprId, u32> = DenseHashMap::new(ExprId::NONE);
        expr_map.set(e_nil, 42);
        assert_eq!(expr_map.find(&e_nil), Some(&42));
        let mut func_map: DenseHashMap<FuncId, u32> = DenseHashMap::new(FuncId::NONE);
        func_map.set(f1, 7);
        func_map.set(FuncId::SYNTHETIC_MAIN, 99);
        assert_eq!(func_map.find(&f1), Some(&7));
        assert_eq!(func_map.find(&FuncId::SYNTHETIC_MAIN), Some(&99));
    }
}
