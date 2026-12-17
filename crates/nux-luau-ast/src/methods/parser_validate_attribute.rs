//! Node: `cxx:Method:Luau.Ast:Ast/src/Parser.cpp:934:Parser::validateAttribute`
//!
//! Validate an `@attr` against the known attribute tables (`kAttributeEntries`
//! plus the FFlag-gated `kDebugAttributeEntries`): resolve its `AstAttr::Type`,
//! reject duplicates, and run the per-attribute argument validator (only
//! `@deprecated` has one). The C++ static tables are inlined here as a `match`
//! rather than a sentinel-terminated array.

use crate::records::ast_array::AstArray;
use crate::records::ast_attr::{AstAttr, AstAttrType};
use crate::records::ast_expr::AstExpr;
use crate::records::ast_name::AstName;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::scratch::{ScratchAttr, ScratchMark};

impl Parser<'_, '_> {
    #[allow(non_snake_case)]
    pub(crate) fn validate_attribute(
        &mut self,
        loc: Location,
        attribute_name: AstName,
        attributes: ScratchMark<ScratchAttr>,
        args: &AstArray<*mut AstExpr>,
    ) -> Result<Option<AstAttrType>, crate::records::parser::ParseAbort> {
        // kAttributeEntries (Parser.cpp): name -> (type, optional args validator).
        // Only "deprecated" carries a validator (deprecatedArgsValidator).
        let mut r#type: Option<AstAttrType> = None;
        let mut has_deprecated_validator = false;

        match self.lexer.names().as_bytes(attribute_name) {
            b"checked" => r#type = Some(AstAttrType::Checked),
            b"native" => r#type = Some(AstAttrType::Native),
            b"deprecated" => {
                r#type = Some(AstAttrType::Deprecated);
                has_deprecated_validator = true;
            }
            // kDebugAttributeEntries: FFlag-gated debug-only attributes.
            b"debugnoinline" if nux_luau_common::FFlag::DebugLuauNoInline.get() => {
                r#type = Some(AstAttrType::DebugNoinline);
            }
            _ => {}
        }

        if let Some(attr_type) = r#type {
            // check that attribute is not duplicated
            let attrs_len = self.scratch_len(attributes);
            for i in 0..attrs_len {
                let Some(&attr_id) = self.scratch_get(attributes, i) else {
                    continue;
                };
                if self
                    .arena
                    .attr(attr_id)
                    .is_some_and(|attr| attr.r#type == attr_type)
                {
                    let attr_str = self.lexer.names().as_str_lossy(attribute_name).into_owned();
                    self.report(
                        loc,
                        format_args!("Cannot duplicate attribute '@{}'", attr_str),
                    )?;
                }
            }

            if has_deprecated_validator {
                let errors_to_report =
                    crate::functions::deprecated_args_validator::deprecated_args_validator(
                        loc, *args,
                    );
                for (error_loc, msg) in errors_to_report {
                    self.report(error_loc, format_args!("{}", msg))?;
                }
            }
        } else if self.lexer.names().as_bytes(attribute_name).is_empty() {
            self.report(loc, format_args!("Attribute name is missing"))?;
        } else {
            let attr_str = self.lexer.names().as_str_lossy(attribute_name).into_owned();
            self.report(loc, format_args!("Invalid attribute '@{}'", attr_str))?;
        }

        Ok(r#type)
    }
}

// Free-function node surface delegating to the method.
#[allow(non_snake_case)]
pub(crate) fn parser_validate_attribute(
    parser: &mut Parser<'_, '_>,
    loc: Location,
    attribute_name: AstName,
    attributes: ScratchMark<ScratchAttr>,
    args: &AstArray<*mut AstExpr>,
) -> Result<Option<AstAttrType>, crate::records::parser::ParseAbort> {
    parser.validate_attribute(loc, attribute_name, attributes, args)
}
