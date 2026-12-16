use crate::records::compile_options::ResolvedCompileOptions;

pub(crate) fn set_compile_options_for_native_compilation(options: &mut ResolvedCompileOptions<'_>) {
    options.optimization_level = 2; // note: this might be removed in the future in favor of --!optimize
    options.type_info_level = 1;
}
