use crate::records::builtin_ast_types::BuiltinAstTypes;
use crate::records::compile_options::HostVectorType;
use nux_luau_ast::records::ast_array::AstArray;
use nux_luau_ast::records::ast_generic_type::AstGenericType;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_stat_type_alias::AstStatTypeAlias;
use nux_luau_ast::records::ast_type::AstType;
use nux_luau_ast::records::ast_type_function::AstTypeFunction;
use nux_luau_ast::records::ast_type_group::AstTypeGroup;
use nux_luau_ast::records::ast_type_intersection::AstTypeIntersection;
use nux_luau_ast::records::ast_type_optional::AstTypeOptional;
use nux_luau_ast::records::ast_type_reference::AstTypeReference;
use nux_luau_ast::records::ast_type_singleton_bool::AstTypeSingletonBool;
use nux_luau_ast::records::ast_type_singleton_string::AstTypeSingletonString;
use nux_luau_ast::records::ast_type_table::AstTypeTable;
use nux_luau_ast::records::ast_type_union::AstTypeUnion;
use nux_luau_ast::rtti::{ast_node_as, ast_node_is};
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_bytecode_type::{
    LuauBytecodeType, LBC_TYPE_ANY, LBC_TYPE_BOOLEAN, LBC_TYPE_FUNCTION, LBC_TYPE_INVALID,
    LBC_TYPE_NIL, LBC_TYPE_NUMBER, LBC_TYPE_OPTIONAL_BIT, LBC_TYPE_STRING, LBC_TYPE_TABLE,
    LBC_TYPE_TAGGED_USERDATA_BASE, LBC_TYPE_USERDATA, LBC_TYPE_VECTOR,
};
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

#[allow(clippy::too_many_arguments)]
pub fn get_type(
    ty: *const AstType,
    generics: AstArray<*mut AstGenericType>,
    type_aliases: &DenseHashMap<AstName, *mut AstStatTypeAlias>,
    host_vector_type: HostVectorType,
    userdata_types: &DenseHashMap<AstName, u8>,
    builtin_types: &BuiltinAstTypes,
    names: &AstNameTable,
    bytecode: &mut BytecodeBuilder<'_>,
    seen_aliases: &mut DenseHashSet<AstName>,
) -> LuauBytecodeType {
    if ty.is_null() {
        return LBC_TYPE_ANY;
    }

    if let Some((spelling, prim)) = builtin_types.builtin_primitive(ty) {
        return if host_vector_type.matches_spelling(spelling) {
            LBC_TYPE_VECTOR
        } else {
            prim
        };
    }

    let node = ty as *mut nux_luau_ast::records::ast_node::AstNode;

    if let Some(ref_node) = unsafe { ast_node_as::<AstTypeReference>(node).as_ref() } {
        if ref_node.prefix.is_some() {
            return LBC_TYPE_ANY;
        }

        // C++ `if (alias && *alias)` — the entry may exist with a NULL value (a
        // block-scoped alias restored to its previous null binding on scope exit), in
        // which case it is NOT in scope and we must fall through to the generic/userdata
        // resolution. Only resolve when the stored pointer is non-null.
        if let Some(alias_ptr) = type_aliases
            .find(&ref_node.name)
            .copied()
            .filter(|p| !p.is_null())
        {
            let alias = unsafe { &*alias_ptr };
            if seen_aliases.contains(&alias.name) {
                seen_aliases.clear();
                return LBC_TYPE_ANY;
            } else {
                seen_aliases.insert(ref_node.name);
                return get_type(
                    alias.type_ptr,
                    alias.generics,
                    type_aliases,
                    host_vector_type,
                    userdata_types,
                    builtin_types,
                    names,
                    bytecode,
                    seen_aliases,
                );
            }
        }

        if crate::functions::is_generic::is_generic(ref_node.name, &generics) {
            return LBC_TYPE_ANY;
        }

        if host_vector_type.matches(names, ref_node.name) {
            return LBC_TYPE_VECTOR;
        }

        let prim = crate::functions::get_primitive_type::get_primitive_type(names, ref_node.name);
        if prim != LBC_TYPE_INVALID {
            return prim;
        }

        if let Some(userdata_index) = userdata_types.find(&ref_node.name) {
            bytecode.use_userdata_type(*userdata_index as u32);
            return LuauBytecodeType(
                LBC_TYPE_TAGGED_USERDATA_BASE
                    .0
                    .saturating_add(u16::from(*userdata_index)),
            );
        }

        // not primitive or alias or generic => host-provided, we assume userdata for now
        return LBC_TYPE_USERDATA;
    } else if ast_node_is::<AstTypeTable>(node) {
        return LBC_TYPE_TABLE;
    } else if ast_node_is::<AstTypeFunction>(node) {
        return LBC_TYPE_FUNCTION;
    } else if let Some(un) = unsafe { ast_node_as::<AstTypeUnion>(node).as_ref() } {
        let mut optional = false;
        let mut r#type = LBC_TYPE_INVALID;

        for &ty in un.types.as_slice() {
            let et = get_type(
                ty,
                generics,
                type_aliases,
                host_vector_type,
                userdata_types,
                builtin_types,
                names,
                bytecode,
                seen_aliases,
            );

            if et == LBC_TYPE_NIL {
                optional = true;
                continue;
            }

            if r#type == LBC_TYPE_INVALID {
                r#type = et;
                continue;
            }

            if r#type != et {
                return LBC_TYPE_ANY;
            }
        }

        if r#type == LBC_TYPE_INVALID {
            return LBC_TYPE_ANY;
        }

        return LuauBytecodeType(
            r#type.0
                | (if optional && (r#type != LBC_TYPE_ANY) {
                    LBC_TYPE_OPTIONAL_BIT.0
                } else {
                    0
                }),
        );
    } else if ast_node_is::<AstTypeIntersection>(node) {
        return LBC_TYPE_ANY;
    } else if let Some(group) = unsafe { ast_node_as::<AstTypeGroup>(node).as_ref() } {
        return get_type(
            group.type_,
            generics,
            type_aliases,
            host_vector_type,
            userdata_types,
            builtin_types,
            names,
            bytecode,
            seen_aliases,
        );
    } else if ast_node_is::<AstTypeOptional>(node) {
        return LBC_TYPE_NIL;
    } else if ast_node_is::<AstTypeSingletonBool>(node) {
        return LBC_TYPE_BOOLEAN; // C++ returns LBC_TYPE_BOOLEAN for `true`/`false`
    } else if ast_node_is::<AstTypeSingletonString>(node) {
        return LBC_TYPE_STRING;
    }

    LBC_TYPE_ANY
}
