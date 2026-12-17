use crate::arena::{AstSlice, LocalId};
use crate::records::ast_class_method::AstClassMethod;
use crate::records::ast_class_property::AstClassProperty;
use crate::records::ast_local::AstLocal;
use crate::records::ast_name::AstName;
use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_class::AstStatClass;
use crate::records::ast_type::AstType;
use crate::records::lexeme::{Lexeme, Type};
use crate::records::location::Location;
use crate::records::name::Name;
use crate::records::parser::Parser;
use crate::scratch::ScratchClassDeclarations;
use crate::type_aliases::ast_class_member::AstClassMember;
use nux_luau_common::records::dense_hash_set::DenseHashSet;
use nux_luau_common::records::variant::Variant2;
use nux_luau_common::FFlag;

const ALLOWED_METAMETHODS: &[&str] = &[
    "__call",
    "__concat",
    "__unm",
    "__add",
    "__sub",
    "__mul",
    "__div",
    "__mod",
    "__pow",
    "__tostring",
    "__eq",
    "__lt",
    "__le",
    "__iter",
    "__len",
    "__idiv",
];

const EXPLICITLY_DISALLOWED_METAMETHODS: &[&str] =
    &["__index", "__newindex", "__mode", "__metatable", "__type"];

impl Parser<'_, '_> {
    pub fn parse_class_stat(
        &mut self,
        start: &Location,
        exported: bool,
    ) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        nux_luau_common::LUAU_ASSERT!(FFlag::DebugLuauUserDefinedClasses.get());
        let name_opt = self.parse_name_opt("type name")?;

        let name = name_opt.unwrap_or_else(|| Name {
            name: self.name_error,
            location: self.lexer.current().location,
        });

        let name_local = {
            let function_depth = self.function_stack.len().saturating_sub(1);
            let loop_depth = self
                .function_stack
                .last()
                .map_or(0, |f| f.loop_depth as usize);
            self.arena.alloc_local(AstLocal::new(
                name.name,
                name.location,
                LocalId::NONE,
                function_depth,
                loop_depth,
                core::ptr::null_mut(),
                true,
            ))
        };

        let mut super_ = core::ptr::null_mut();
        if self.lexer.current().r#type == Type::Name
            && self
                .lexer
                .names()
                .eq_str(self.lexer.current().data.as_name(), "extends")
        {
            self.next_lexeme();
            super_ = self.parse_class_ref_expr()?;
        }

        let mut guard = self.scratch_guard::<ScratchClassDeclarations>();
        let declarations = guard.mark();
        let p = guard.parser();

        let mut class_member_namespace: DenseHashSet<AstName> =
            DenseHashSet::new(AstName::default());

        while p.lexer.current().r#type != Type::ReservedEnd && p.lexer.current().r#type != Type::Eof
        {
            let mut qualifier_location: Option<Location> = None;
            if p.lexer.current().r#type == Type::Name
                && p.lexer
                    .names()
                    .eq_str(p.lexer.current().data.as_name(), "public")
            {
                qualifier_location = Some(p.lexer.current().location);
                p.next_lexeme();
            }

            if qualifier_location.is_some() && p.lexer.current().r#type != Type::ReservedFunction {
                let Some(prop_name) = p.parse_name_opt("class property name")? else {
                    continue;
                };

                let mut prop_type: *mut AstType = core::ptr::null_mut();
                let mut type_colon_location: Option<Location> = None;

                if p.lexer.current().r#type == Type(':' as i32) {
                    type_colon_location = Some(p.lexer.current().location);
                    p.next_lexeme();
                    prop_type = p.parse_type_bool(false)?;
                }

                if p.lexer.names().as_bytes(prop_name.name).starts_with(b"__") {
                    p.report_location_c_char_item(
                        prop_name.location,
                        format_args!("Class properties cannot start with '__'"),
                    )?;
                }

                if class_member_namespace.contains(&prop_name.name) {
                    let dup_name = p.lexer.names().as_str_lossy(prop_name.name).into_owned();
                    p.report_location_c_char_item(
                        prop_name.location,
                        format_args!("Duplicate class member '{}'", dup_name),
                    )?;
                } else {
                    class_member_namespace.insert(prop_name.name);

                    nux_luau_common::LUAU_ASSERT!(
                        prop_type.is_null() == type_colon_location.is_none()
                    );
                    p.scratch_push(
                        declarations,
                        Variant2::V0(AstClassProperty {
                            qualifier_location: qualifier_location.unwrap_or_default(),
                            name: prop_name.name,
                            name_location: prop_name.location,
                            type_colon_location,
                            ty: prop_type,
                        }),
                    );
                }
            } else if p.lexer.current().r#type == Type::ReservedFunction {
                let match_function = *p.lexer.current();
                p.next_lexeme();

                let name = p.parse_name("method name")?;

                p.push_match_recovery_stop(Type::ReservedEnd.0 as usize);

                let (body, _) = p.parse_function_body(
                    false,
                    &match_function,
                    &name.name,
                    None,
                    AstSlice::EMPTY,
                    false,
                    None,
                )?;

                p.pop_match_recovery_stop(Type::ReservedEnd.0 as usize);

                let first_arg_id = {
                    let body_args = unsafe { (*body).args };
                    p.arena.locals(body_args).first().copied()
                };
                let first_arg_info = first_arg_id.and_then(|id| {
                    let first_arg = p.arena.local(id)?;
                    if !first_arg.annotation.is_null() {
                        Some((first_arg.name, unsafe {
                            (*first_arg.annotation).base.location
                        }))
                    } else {
                        None
                    }
                });
                if let Some((first_arg_name, annot_loc)) = first_arg_info {
                    if p.lexer.names().eq_str(first_arg_name, "self") {
                        p.report_location_c_char_item(
                            annot_loc,
                            format_args!("The 'self' parameter cannot have a type annotation"),
                        )?;
                    }
                }

                let bad_metamethod = p.lexer.names().as_str(name.name).and_then(|name_str| {
                    if !name_str.starts_with("__") {
                        None
                    } else if EXPLICITLY_DISALLOWED_METAMETHODS.contains(&name_str) {
                        Some((true, alloc::string::String::from(name_str)))
                    } else if !ALLOWED_METAMETHODS.contains(&name_str) {
                        Some((false, alloc::string::String::from(name_str)))
                    } else {
                        None
                    }
                });
                if let Some((disallowed, name_owned)) = bad_metamethod {
                    if disallowed {
                        p.report_location_c_char_item(
                            name.location,
                            format_args!("Classes cannot define '{}' as a metamethod", name_owned),
                        )?;
                    } else {
                        p.report_location_c_char_item(
                            name.location,
                            format_args!(
                                "Cannot use '{}' as a method name: names starting with '__' are reserved",
                                name_owned
                            ),
                        )?;
                    }
                }

                if class_member_namespace.contains(&name.name) {
                    let dup_name = p.lexer.names().as_str_lossy(name.name).into_owned();
                    p.report_location_c_char_item(
                        name.location,
                        format_args!("Duplicate class member '{}'", dup_name),
                    )?;
                } else {
                    class_member_namespace.insert(name.name);

                    p.scratch_push(
                        declarations,
                        Variant2::V1(AstClassMethod {
                            qualifier_location,
                            keyword_location: match_function.location,
                            function_name: name.name,
                            name_location: name.location,
                            function: body,
                        }),
                    );
                }
            } else {
                let loc = p.lexer.current().location;
                p.report_location_c_char_item(
                    loc,
                    format_args!(
                        "Only class properties and functions can be declared within a class"
                    ),
                )?;
                p.next_lexeme();
            }
        }

        let end = p.lexer.current().location;
        p.expect_and_consume_type(Type::ReservedEnd, "class")?;
        let location = Location::new(start.begin, end.end);

        let (name_local_loc, name_local_name) = p
            .arena
            .local(name_local)
            .map_or((name.location, name.name), |l| (l.location, l.name));
        if p.recursion_counter > 1 {
            let cls_name = p.lexer.names().as_str_lossy(name_local_name).into_owned();
            p.report_location_c_char_item(
                name_local_loc,
                format_args!(
                    "Cannot declare class '{}' inside another statement or expression",
                    cls_name
                ),
            )?;
        }

        let copied_declarations = p.copy_scratch(declarations);
        let cls: *mut AstStatClass = p.alloc(AstStatClass::new(
            location,
            name_local,
            super_,
            copied_declarations,
            exported,
        ));

        if p.classes_within_module.contains(&name_local_name) {
            let expressions = p.copy_initializer_list_t(&[]);
            let statements = p.copy_initializer_list_t(&[cls as *mut AstStat]);
            let cls_name = p.lexer.names().as_str_lossy(name_local_name).into_owned();
            return Ok(p.report_stat_error(
                name_local_loc,
                expressions,
                statements,
                format_args!(
                    "A class named '{}' has already been declared in this module",
                    cls_name
                ),
            )? as *mut AstStat);
        }
        p.classes_within_module.set(name_local_name, cls);
        Ok(cls as *mut AstStat)
    }
}
