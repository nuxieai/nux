use crate::enums::ast_table_access::AstTableAccess;
use crate::records::ast_array::AstArray;
use crate::records::ast_attr::AstAttr;
use crate::records::ast_declared_extern_type_property::AstDeclaredExternTypeProperty;
use crate::records::ast_name::AstName;
use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_declare_extern_type::AstStatDeclareExternType;
use crate::records::ast_stat_declare_function::AstStatDeclareFunction;
use crate::records::ast_stat_declare_global::AstStatDeclareGlobal;
use crate::records::ast_type_list::AstTypeList;
use crate::records::ast_type_pack_explicit::AstTypePackExplicit;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::name::Name;
use crate::records::parser::Parser;
use crate::scratch::{ScratchArgName, ScratchBinding, ScratchDeclaredClassProps, ScratchType};
use crate::type_aliases::ast_argument_name::AstArgumentName;
use nux_luau_common::FFlag;

impl Parser<'_, '_> {
    pub fn parse_declaration(
        &mut self,
        start: &Location,
        attributes: &AstArray<*mut AstAttr>,
    ) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        // `declare` token is already parsed at this point

        if (attributes.size != 0) && (self.lexer.current().r#type != Type::ReservedFunction) {
            let loc = self.lexer.current().location;
            let current_str = self.lexer.current().to_string(self.lexer.source());
            return Ok(self.report_stat_error(
                loc,
                AstArray::default(),
                AstArray::default(),
                format_args!(
                    "Expected a function type declaration after attribute, but got {} instead",
                    current_str
                ),
            )? as *mut AstStat);
        }

        Ok(if self.lexer.current().r#type == Type::ReservedFunction {
            self.next_lexeme();

            let global_name = self.parse_name("global function name")?;
            let (generics, generic_packs) =
                self.parse_generic_type_list(false, None, None, None)?;

            let match_paren = MatchLexeme::new(self.lexer.current());

            self.expect_and_consume_type(Type('(' as i32), "global function declaration")?;

            let mut args_guard = self.scratch_guard::<ScratchBinding>();
            let args = args_guard.mark();
            let p = args_guard.parser();

            let mut vararg = false;
            let mut vararg_location = Location::default();
            let mut vararg_annotation = core::ptr::null_mut();

            if p.lexer.current().r#type != Type(')' as i32) {
                let res = p.parse_binding_list(args, true, None, None, None, false)?;
                vararg = res.0;
                vararg_location = res.1;
                vararg_annotation = res.2;
            }

            p.expect_match_and_consume(')', &match_paren, false)?;

            let mut ret_types = p.parse_optional_return_type(None)?;
            if ret_types.is_null() {
                let loc = p.lexer.current().location;
                ret_types = p.alloc(AstTypePackExplicit::new(loc, AstTypeList::default()))
                    as *mut crate::records::ast_type_pack::AstTypePack;
            }
            let end = p.lexer.current().location;

            let mut vars_guard = p.scratch_guard2::<ScratchType, ScratchArgName>();
            let (vars, var_names) = vars_guard.marks();
            let p = vars_guard.parser();

            let args_len = p.scratch_len(args);
            for i in 0..args_len {
                let Some((annotation, name_val, name_loc)) = p
                    .scratch_get(args, i)
                    .map(|b| (b.annotation, b.name.name, b.name.location))
                else {
                    continue;
                };
                if annotation.is_null() {
                    return Ok(p.report_stat_error(
                        Location::new(start.begin, end.end),
                        AstArray::default(),
                        AstArray::default(),
                        format_args!("All declaration parameters must be annotated"),
                    )? as *mut AstStat);
                }

                p.scratch_push(vars, annotation);
                p.scratch_push(var_names, (name_val, name_loc));
            }

            if vararg && vararg_annotation.is_null() {
                return Ok(p.report_stat_error(
                    Location::new(start.begin, end.end),
                    AstArray::default(),
                    AstArray::default(),
                    format_args!("All declaration parameters must be annotated"),
                )? as *mut AstStat);
            }

            let param_types = p.copy_scratch(vars);
            let param_names = p.copy_scratch(var_names);
            p.alloc(AstStatDeclareFunction {
                base: crate::records::ast_stat::AstStat::new(
                    <AstStatDeclareFunction as crate::rtti::AstNodeClass>::CLASS_INDEX,
                    Location::new(start.begin, end.end),
                ),
                attributes: *attributes,
                name: global_name.name,
                name_location: global_name.location,
                generics,
                generic_packs,
                params: AstTypeList {
                    types: param_types,
                    tail_type: vararg_annotation,
                },
                param_names,
                vararg,
                vararg_location,
                ret_types,
            }) as *mut AstStat
        } else if if FFlag::LuauDisallowExternClassInTypeDefinitions.get() {
            AstName::ast_name_c_char(self.lexer.current().data.as_name())
                .operator_eq_c_char(c"extern".as_ptr())
        } else {
            (AstName::ast_name_c_char(self.lexer.current().data.as_name())
                .operator_eq_c_char(c"class".as_ptr())
                && (if FFlag::LuauAllowGlobalDeclarationToBeCalledClass.get() {
                    self.lexer.lookahead().r#type != Type(':' as i32)
                } else {
                    true
                }))
                || AstName::ast_name_c_char(self.lexer.current().data.as_name())
                    .operator_eq_c_char(c"extern".as_ptr())
        } {
            let mut found_extern = false;
            if AstName::ast_name_c_char(self.lexer.current().data.as_name())
                .operator_eq_c_char(c"extern".as_ptr())
            {
                if !FFlag::LuauDisallowExternClassInTypeDefinitions.get() {
                    found_extern = true;
                }
                self.next_lexeme();
                if AstName::ast_name_c_char(self.lexer.current().data.as_name())
                    .operator_ne_c_char(c"type".as_ptr())
                {
                    let got = self.lexer.current().data.as_name();
                    let got_str = if got.is_null() {
                        alloc::borrow::Cow::Borrowed("")
                    } else {
                        unsafe { core::ffi::CStr::from_ptr(got).to_string_lossy() }
                    };
                    return Ok(self.report_stat_error(
                        self.lexer.current().location,
                        AstArray::default(),
                        AstArray::default(),
                        format_args!(
                            "Expected `type` keyword after `extern`, but got {} instead",
                            got_str
                        ),
                    )? as *mut AstStat);
                }
            }

            self.next_lexeme();

            let class_start = self.lexer.current().location;
            let class_name = self.parse_name("type name")?;
            let mut super_name: Option<AstName> = None;

            if AstName::ast_name_c_char(self.lexer.current().data.as_name())
                .operator_eq_c_char(c"extends".as_ptr())
            {
                self.next_lexeme();
                super_name = Some(self.parse_name("supertype name")?.name);
            }

            if FFlag::LuauDisallowExternClassInTypeDefinitions.get() || found_extern {
                if AstName::ast_name_c_char(self.lexer.current().data.as_name())
                    .operator_ne_c_char(c"with".as_ptr())
                {
                    let got = self.lexer.current().data.as_name();
                    let got_str = if got.is_null() {
                        alloc::borrow::Cow::Borrowed("")
                    } else {
                        unsafe { core::ffi::CStr::from_ptr(got).to_string_lossy() }
                    };
                    self.report(
                        self.lexer.current().location,
                        format_args!(
                            "Expected `with` keyword before listing properties of the external type, but got {} instead",
                            got_str
                        ),
                    )?;
                } else {
                    self.next_lexeme();
                }
            }

            let mut props_guard = self.scratch_guard::<ScratchDeclaredClassProps>();
            let props = props_guard.mark();
            let p = props_guard.parser();
            let mut indexer: *mut crate::records::ast_table_indexer::AstTableIndexer =
                core::ptr::null_mut();

            while p.lexer.current().r#type != Type::ReservedEnd {
                let mut attributes = AstArray::<*mut AstAttr>::default();

                if p.lexer.current().r#type == Type::Attribute
                    || p.lexer.current().r#type == Type::AttributeOpen
                {
                    attributes = p.parse_attributes(false)?;

                    if p.lexer.current().r#type != Type::ReservedFunction {
                        let loc = p.lexer.current().location;
                        let current_str = p.lexer.current().to_string(p.lexer.source());
                        return Ok(p.report_stat_error(
                            loc,
                            AstArray::default(),
                            AstArray::default(),
                            format_args!(
                                "Expected a method type declaration after attribute, but got {} instead",
                                current_str
                            ),
                        )? as *mut AstStat);
                    }
                }

                // There are two possibilities: Either it's a property or a function.
                if p.lexer.current().r#type == Type::ReservedFunction {
                    let method = p.parse_declared_extern_type_method(&attributes)?;
                    p.scratch_push(props, method);
                } else if p.lexer.current().r#type == Type('[' as i32) {
                    let begin = *p.lexer.current();
                    p.next_lexeme(); // [

                    if (p.lexer.current().r#type == Type::RawString
                        || p.lexer.current().r#type == Type::QuotedString)
                        && p.lexer.lookahead().r#type == Type(']' as i32)
                    {
                        let name_begin = p.lexer.current().location;
                        let chars = p.parse_char_array(None);

                        let name_end = *p.lexer.previous_location();

                        p.expect_match_and_consume(']', &MatchLexeme::new(&begin), false)?;
                        p.expect_and_consume_char(':', "property type annotation")?;
                        let ty = p.parse_type_bool(false)?;

                        // since AstName contains a char*, it can't contain null
                        let mut contains_null = false;
                        if let Some(ref c) = chars {
                            for &ch in c.as_slice() {
                                if ch == 0 {
                                    contains_null = true;
                                    break;
                                }
                            }
                        }

                        if let Some(chars) = chars.filter(|_| !contains_null) {
                            let prev_end = p.lexer.previous_location().end;
                            p.scratch_push(
                                props,
                                AstDeclaredExternTypeProperty {
                                    name: AstName { value: chars.data },
                                    name_location: Location::new(name_begin.begin, name_end.end),
                                    ty,
                                    is_method: false,
                                    location: Location::new(begin.location.begin, prev_end),
                                    access: AstTableAccess::ReadWrite,
                                },
                            );
                        } else {
                            p.report(
                                begin.location,
                                format_args!(
                                    "String literal contains malformed escape sequence or \\0"
                                ),
                            )?;
                        }
                    } else if !indexer.is_null() {
                        let bad_indexer_res =
                            p.parse_table_indexer(AstTableAccess::ReadWrite, None, begin)?;
                        let bad_indexer = bad_indexer_res.node;
                        p.report(
                            unsafe { (*bad_indexer).location },
                            format_args!("Cannot have more than one indexer on an extern type"),
                        )?;
                    } else {
                        indexer = p
                            .parse_table_indexer(AstTableAccess::ReadWrite, None, begin)?
                            .node;
                    }
                } else {
                    let mut access = AstTableAccess::ReadWrite;

                    if p.lexer.current().r#type == Type::Name
                        && p.lexer.lookahead().r#type != Type(':' as i32)
                    {
                        let current_name = p.lexer.current().data.as_name();
                        if AstName::ast_name_c_char(current_name)
                            .operator_eq_c_char(c"read".as_ptr())
                        {
                            access = AstTableAccess::Read;
                            p.lexer.next();
                        } else if AstName::ast_name_c_char(current_name)
                            .operator_eq_c_char(c"write".as_ptr())
                        {
                            access = AstTableAccess::Write;
                            p.lexer.next();
                        } else {
                            let got = p.lexer.current().data.as_name();
                            let got_str = if got.is_null() {
                                alloc::borrow::Cow::Borrowed("")
                            } else {
                                unsafe { core::ffi::CStr::from_ptr(got).to_string_lossy() }
                            };
                            let loc = p.lexer.current().location;
                            p.report(
                                loc,
                                format_args!(
                                    "Expected blank or 'read' or 'write' attribute, got '{}'",
                                    got_str
                                ),
                            )?;
                            p.lexer.next();
                        }
                    }

                    let prop_start = p.lexer.current().location;
                    let Some(prop_name) = p.parse_name_opt("property name")? else {
                        break;
                    };

                    p.expect_and_consume_char(':', "property type annotation")?;
                    let prop_type = p.parse_type_bool(false)?;
                    let prev_end = p.lexer.previous_location().end;
                    p.scratch_push(
                        props,
                        AstDeclaredExternTypeProperty {
                            name: prop_name.name,
                            name_location: prop_name.location,
                            ty: prop_type,
                            is_method: false,
                            location: Location::new(prop_start.begin, prev_end),
                            access,
                        },
                    );
                }
            }

            let class_end = p.lexer.current().location;
            p.next_lexeme(); // skip past `end`

            let copied_props = p.copy_scratch(props);
            p.alloc(AstStatDeclareExternType::new(
                Location::new(class_start.begin, class_end.end),
                class_name.name,
                super_name,
                copied_props,
                indexer,
            )) as *mut AstStat
        } else if let Some(global_name) = self.parse_name_opt("global variable name")? {
            self.expect_and_consume_char(':', "global variable declaration")?;

            let ty = self.parse_type_bool(true)?;
            let ty_end = unsafe { (*ty).base.location.end };
            self.alloc(AstStatDeclareGlobal::new(
                Location::new(start.begin, ty_end),
                global_name.name,
                global_name.location,
                ty,
            )) as *mut AstStat
        } else {
            self.report_stat_error(
                *start,
                AstArray::default(),
                AstArray::default(),
                format_args!(
                    "declare must be followed by an identifier, 'function', or 'extern type'"
                ),
            )? as *mut AstStat
        })
    }
}
