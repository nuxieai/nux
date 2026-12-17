use crate::records::builtin_ast_types::{BuiltinAstTypes, ResolvedType, TypeAliasSlot};
use crate::records::compile_options::HostVectorType;
use nux_luau_ast::arena::{AstArena, AstSlice, GenericTypeId};
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_type::AstTypeKind;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_bytecode_type::{
    LuauBytecodeType, LBC_TYPE_ANY, LBC_TYPE_BOOLEAN, LBC_TYPE_FUNCTION, LBC_TYPE_INVALID,
    LBC_TYPE_NIL, LBC_TYPE_OPTIONAL_BIT, LBC_TYPE_STRING, LBC_TYPE_TABLE,
    LBC_TYPE_TAGGED_USERDATA_BASE, LBC_TYPE_USERDATA, LBC_TYPE_VECTOR,
};
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

#[allow(clippy::too_many_arguments)]
pub fn get_type(
    arena: &AstArena,
    ty: ResolvedType,
    generics: AstSlice<GenericTypeId>,
    type_aliases: &DenseHashMap<AstName, TypeAliasSlot>,
    host_vector_type: HostVectorType,
    userdata_types: &DenseHashMap<AstName, u8>,
    builtin_types: &BuiltinAstTypes,
    names: &AstNameTable,
    bytecode: &mut BytecodeBuilder<'_>,
    seen_aliases: &mut DenseHashSet<AstName>,
) -> LuauBytecodeType {
    if let Some((spelling, prim)) = builtin_types.builtin_primitive(ty) {
        return if host_vector_type.matches_spelling(spelling) {
            LBC_TYPE_VECTOR
        } else {
            prim
        };
    }

    let ResolvedType::Ast(type_id) = ty else {
        return LBC_TYPE_ANY;
    };

    let Some(node) = arena.type_node(type_id) else {
        return LBC_TYPE_ANY;
    };

    match &node.kind {
        AstTypeKind::Reference(ref_id) => {
            let Some(ref_node) = arena.type_reference(*ref_id) else {
                return LBC_TYPE_ANY;
            };
            if ref_node.prefix.is_some() {
                return LBC_TYPE_ANY;
            }

            // C++ `if (alias && *alias)` — the entry may exist with a `None`
            // slot (a block-scoped alias restored to its previous absent
            // binding on scope exit), in which case it is NOT in scope and we
            // must fall through to generic/userdata resolution.
            if let Some(alias) = type_aliases.find(&ref_node.name).and_then(|slot| slot.0) {
                if seen_aliases.contains(&ref_node.name) {
                    seen_aliases.clear();
                    return LBC_TYPE_ANY;
                } else {
                    seen_aliases.insert(ref_node.name);
                    return get_type(
                        arena,
                        ResolvedType::from_type_id(alias.type_id),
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

            if crate::functions::is_generic::is_generic(arena, ref_node.name, generics) {
                return LBC_TYPE_ANY;
            }

            if host_vector_type.matches(names, ref_node.name) {
                return LBC_TYPE_VECTOR;
            }

            let prim =
                crate::functions::get_primitive_type::get_primitive_type(names, ref_node.name);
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
            LBC_TYPE_USERDATA
        }
        AstTypeKind::Table(_) => LBC_TYPE_TABLE,
        AstTypeKind::Function(_) => LBC_TYPE_FUNCTION,
        AstTypeKind::Union(un) => {
            let mut optional = false;
            let mut r#type = LBC_TYPE_INVALID;

            for &member in arena.types(un.types) {
                let et = get_type(
                    arena,
                    ResolvedType::from_type_id(member),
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

            LuauBytecodeType(
                r#type.0
                    | (if optional && (r#type != LBC_TYPE_ANY) {
                        LBC_TYPE_OPTIONAL_BIT.0
                    } else {
                        0
                    }),
            )
        }
        AstTypeKind::Intersection(_) => LBC_TYPE_ANY,
        AstTypeKind::Group(group) => get_type(
            arena,
            ResolvedType::from_type_id(group.type_),
            generics,
            type_aliases,
            host_vector_type,
            userdata_types,
            builtin_types,
            names,
            bytecode,
            seen_aliases,
        ),
        AstTypeKind::Optional(_) => LBC_TYPE_NIL,
        AstTypeKind::SingletonBool(_) => LBC_TYPE_BOOLEAN,
        AstTypeKind::SingletonString(_) => LBC_TYPE_STRING,
        AstTypeKind::Typeof(_) | AstTypeKind::Error(_) => LBC_TYPE_ANY,
    }
}
