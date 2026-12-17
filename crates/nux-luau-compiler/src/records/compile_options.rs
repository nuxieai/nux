use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;

use crate::functions::compile::SafeCompileOptions;
use crate::type_aliases::library_member_constant_callback::LibraryMemberConstantCallback;
use crate::type_aliases::library_member_type_callback::LibraryMemberTypeCallback;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct CompileOptions {
    pub optimization_level: core::ffi::c_int,
    pub debug_level: core::ffi::c_int,
    pub type_info_level: core::ffi::c_int,
    pub coverage_level: core::ffi::c_int,
    pub vector_lib: *const core::ffi::c_char,
    pub vector_ctor: *const core::ffi::c_char,
    pub vector_type: *const core::ffi::c_char,
    pub vector_precision: core::ffi::c_int,
    pub mutable_globals: *const *const core::ffi::c_char,
    pub userdata_types: *const *const core::ffi::c_char,
    pub libraries_with_known_members: *const *const core::ffi::c_char,
    pub library_member_type_cb: LibraryMemberTypeCallback,
    pub library_member_constant_cb: LibraryMemberConstantCallback,
    pub disabled_builtins: *const *const core::ffi::c_char,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self {
            optimization_level: 1,
            debug_level: 1,
            type_info_level: 0,
            coverage_level: 0,
            vector_lib: core::ptr::null(),
            vector_ctor: core::ptr::null(),
            vector_type: core::ptr::null(),
            vector_precision: 0,
            mutable_globals: core::ptr::null(),
            userdata_types: core::ptr::null(),
            libraries_with_known_members: core::ptr::null(),
            library_member_type_cb: None,
            library_member_constant_cb: None,
            disabled_builtins: core::ptr::null(),
        }
    }
}

/// Safe internal representation of [`CompileOptions`] / [`SafeCompileOptions`].
///
/// Raw C-string pointers from legacy/FFI callers are decoded once at the
/// boundary via [`ResolvedCompileOptions::from_raw`], while safe Rust callers
/// borrow directly from [`SafeCompileOptions`] via
/// [`ResolvedCompileOptions::from_safe`] without `CString` round-tripping.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedCompileOptions<'a> {
    pub optimization_level: i32,
    pub debug_level: i32,
    pub type_info_level: i32,
    pub coverage_level: i32,
    pub vector_lib: Option<Cow<'a, str>>,
    pub vector_ctor: Option<Cow<'a, str>>,
    pub vector_type: Option<Cow<'a, str>>,
    pub vector_precision: i32,
    pub mutable_globals: Cow<'a, [String]>,
    pub userdata_types: Cow<'a, [String]>,
    pub libraries_with_known_members: Cow<'a, [String]>,
    pub library_member_type_cb: LibraryMemberTypeCallback,
    pub library_member_constant_cb: LibraryMemberConstantCallback,
    pub disabled_builtins: Cow<'a, [String]>,
}

impl Default for ResolvedCompileOptions<'static> {
    fn default() -> Self {
        Self {
            optimization_level: 1,
            debug_level: 1,
            type_info_level: 0,
            coverage_level: 0,
            vector_lib: None,
            vector_ctor: None,
            vector_type: None,
            vector_precision: 0,
            mutable_globals: Cow::Borrowed(&[]),
            userdata_types: Cow::Borrowed(&[]),
            libraries_with_known_members: Cow::Borrowed(&[]),
            library_member_type_cb: None,
            library_member_constant_cb: None,
            disabled_builtins: Cow::Borrowed(&[]),
        }
    }
}

fn check_no_interior_nul(field: &str, value: &str) -> Result<(), String> {
    if value.as_bytes().contains(&0) {
        return Err(alloc::format!(
            "invalid compile option `{field}`: contains interior NUL byte"
        ));
    }
    Ok(())
}

fn check_list_no_interior_nul(field: &str, values: &[String]) -> Result<(), String> {
    for value in values {
        check_no_interior_nul(field, value)?;
    }
    Ok(())
}

impl<'a> ResolvedCompileOptions<'a> {
    pub(crate) fn from_safe(options: &'a SafeCompileOptions) -> Result<Self, String> {
        if let Some(s) = options.vector_lib.as_deref() {
            check_no_interior_nul("vector_lib", s)?;
        }
        if let Some(s) = options.vector_ctor.as_deref() {
            check_no_interior_nul("vector_ctor", s)?;
        }
        if let Some(s) = options.vector_type.as_deref() {
            check_no_interior_nul("vector_type", s)?;
        }
        check_list_no_interior_nul("mutable_globals", &options.mutable_globals)?;
        check_list_no_interior_nul("userdata_types", &options.userdata_types)?;
        check_list_no_interior_nul(
            "libraries_with_known_members",
            &options.libraries_with_known_members,
        )?;
        check_list_no_interior_nul("disabled_builtins", &options.disabled_builtins)?;

        Ok(Self {
            optimization_level: options.optimization_level,
            debug_level: options.debug_level,
            type_info_level: options.type_info_level,
            coverage_level: options.coverage_level,
            vector_lib: options.vector_lib.as_deref().map(Cow::Borrowed),
            vector_ctor: options.vector_ctor.as_deref().map(Cow::Borrowed),
            vector_type: options.vector_type.as_deref().map(Cow::Borrowed),
            vector_precision: options.vector_precision,
            mutable_globals: Cow::Borrowed(&options.mutable_globals),
            userdata_types: Cow::Borrowed(&options.userdata_types),
            libraries_with_known_members: Cow::Borrowed(&options.libraries_with_known_members),
            library_member_type_cb: None,
            library_member_constant_cb: None,
            disabled_builtins: Cow::Borrowed(&options.disabled_builtins),
        })
    }
}

/// Resolved host vector type matcher for bytecode type-info generation.
///
/// Matches parsed `AstTypeReference` nodes via interned [`AstName`] equality
/// and also matches static [`crate::records::builtin_ast_types::BuiltinAstTypes`]
/// names by spelling when a configured `vector_type` overlaps a builtin name.
#[derive(Debug, Clone, Copy, Default)]
pub struct HostVectorType {
    interned: AstName,
    static_builtin: Option<&'static str>,
}

impl HostVectorType {
    pub(crate) fn from_option(names: &AstNameTable, vector_type: Option<&str>) -> Self {
        let Some(name) = vector_type else {
            return Self::default();
        };
        let static_builtin = match name {
            "boolean" => Some("boolean"),
            "number" => Some("number"),
            "integer" => Some("integer"),
            "string" => Some("string"),
            "vector" => Some("vector"),
            _ => None,
        };
        Self {
            interned: lookup_ast_name(names, name),
            static_builtin,
        }
    }

    #[inline]
    pub(crate) fn matches(&self, names: &AstNameTable, name: AstName) -> bool {
        if !self.interned.is_empty() && name == self.interned {
            return true;
        }
        if let Some(static_name) = self.static_builtin {
            return names.eq_str(name, static_name);
        }
        false
    }

    #[inline]
    pub(crate) fn matches_spelling(&self, spelling: &str) -> bool {
        self.static_builtin == Some(spelling)
    }
}

/// Internal compilation option input passed across the parse/compile boundary.
///
/// Raw [`CompileOptions`] pointers are only dereferenced after parsing succeeds
/// and only for fields actually read at the effective optimization / type-info
/// levels.
#[derive(Debug, Clone, Copy)]
pub(crate) enum CompileOptionsInput<'a> {
    Raw(&'a CompileOptions),
    Safe(&'a ResolvedCompileOptions<'a>),
}

impl<'a> CompileOptionsInput<'a> {
    #[inline]
    pub(crate) fn optimization_level(&self) -> i32 {
        match *self {
            Self::Raw(raw) => raw.optimization_level,
            Self::Safe(safe) => safe.optimization_level,
        }
    }

    #[inline]
    pub(crate) fn type_info_level(&self) -> i32 {
        match *self {
            Self::Raw(raw) => raw.type_info_level,
            Self::Safe(safe) => safe.type_info_level,
        }
    }

    pub(crate) fn resolve(
        &self,
        optimization_level: i32,
        type_info_level: i32,
    ) -> ResolvedCompileOptions<'a> {
        match *self {
            Self::Raw(raw) => ResolvedCompileOptions::from_raw_for_levels(
                raw,
                optimization_level,
                type_info_level,
            ),
            Self::Safe(safe) => {
                let mut resolved = safe.clone();
                resolved.optimization_level = optimization_level;
                resolved.type_info_level = type_info_level;
                resolved
            }
        }
    }
}

impl ResolvedCompileOptions<'static> {
    pub(crate) fn from_raw_for_levels(
        raw: &CompileOptions,
        optimization_level: i32,
        type_info_level: i32,
    ) -> Self {
        crate::ffi::resolve_raw_compile_options(raw, optimization_level, type_info_level)
    }
}

/// Look up an interned [`AstName`] by Rust string slice without requiring a
/// trailing NUL byte. Empty option strings always return [`AstName::NONE`] so
/// they never match an interned empty quoted property name.
#[inline]
pub(crate) fn lookup_ast_name(names: &AstNameTable, s: &str) -> AstName {
    if s.is_empty() {
        return AstName::new();
    }
    names.get_str(s)
}
