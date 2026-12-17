//! Typed AST arena, compact 4-byte node handles, and 8-byte arena slices.
//!
//! Replaces legacy raw-pointer bump allocations for migrated AST node families
//! (`AstAttr`, `AstLocal`, `AstType*`, `AstTypePack*`, `AstGenericType*`,
//! `AstTableIndexer`, and subsequent slices) with safe, owned `Vec`-backed
//! storage carried directly on [`crate::records::parse_result::ParseResult`].
//!
//! - [`AttrId`], [`LocalId`], [`TypeId`], [`TypePackId`], [`GenericTypeId`],
//!   [`GenericTypePackId`], and [`TableIndexerId`] are 4-byte `Copy` handles
//!   (`0` = empty sentinel, 1-based indexing into the owning [`AstArena`]).
//! - [`AstSlice<T>`] is an 8-byte `Copy`, `Drop`-free `(start, len)` span into
//!   the corresponding flat list vector on [`AstArena`].
//! - Allocation helpers are marked `#[inline(never)]` so recursive parser
//!   frames stay small on 2 MiB debug/WASM worker stacks.

use crate::records::ast_attr::AstAttr;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_generic_type::AstGenericType;
use crate::records::ast_generic_type_pack::AstGenericTypePack;
use crate::records::ast_local::AstLocal;
use crate::records::ast_name::AstName;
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
use crate::type_aliases::ast_argument_name::AstArgumentName;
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
    pub fn alloc_type_typeof(&mut self, location: Location, expr: *mut AstExpr) -> TypeId {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enums::ast_table_access::AstTableAccess;
    use crate::records::ast_array::AstArray;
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
        assert!(!core::mem::needs_drop::<AstTypeNode>());
        assert!(!core::mem::needs_drop::<AstTypePackNode>());
        assert_eq!(core::mem::size_of::<AstSlice<AttrId>>(), 8);
        assert_eq!(core::mem::size_of::<AstSlice<LocalId>>(), 8);
        assert_eq!(core::mem::size_of::<AstSlice<TypeId>>(), 8);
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
                AstArray::default(),
                AstName::NONE,
            ),
        );
        let a2 = arena.alloc_attr(
            AstAttr::ast_attr_location_type_item_ast_array_ast_expr_ast_name(
                Location::default(),
                AstAttrType::Checked,
                AstArray::default(),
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
    }
}
