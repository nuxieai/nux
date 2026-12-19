//! Product-specific additions to the otherwise product-neutral Apple C runtime.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unreachable,
        clippy::arithmetic_side_effects,
        clippy::unwrap_in_result
    )
)]

#[used]
static BUILD_PROVENANCE: &str = env!("NUX_APPLE_PRODUCT_EXTENSION_BUILD_PROVENANCE");

// Link `nux-machine-capi` into the unified Apple staticlib so all `nux_machine_*`
// C ABI entrypoints are exported alongside `nux_*` from one fat-LTO archive.
#[cfg(feature = "apple-runtime")]
extern crate nux_machine_capi;

/// Import caller-authenticated Nuxie scene bytes after enabling the authored-
/// data converter format and trusted native-shader authority used by published
/// product experiences.
///
/// This upper-leaf entrypoint is deliberately product-named. Baseline
/// [`nux_capi::nux_file_import_metal`] remains product-neutral and never
/// depends upward on Nuxie's authored-data rules.
///
/// # Safety
///
/// The pointers and lengths must satisfy the same contract as
/// [`nux_capi::nux_file_import_metal`]. The caller must also establish
/// that native shader payloads were emitted by Nuxie's trusted exporter; a
/// package signature over arbitrary shader source is not sufficient.
#[cfg(all(feature = "apple-runtime", any(target_os = "ios", target_os = "macos")))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_product_file_import_configured(
    renderer: *mut nux_capi::NuxRenderer,
    bytes: *const u8,
    len: usize,
    config: *const nux_capi::NuxFileImportConfig,
    out_file: *mut *mut nux_capi::NuxFile,
    out_result: *mut *mut nux_capi::NuxCapiResult,
) -> nux_capi::NuxStatus {
    unsafe {
        nux_capi::nux_file_import_metal_with_trusted_native_shaders_and_program_adapter(
            renderer,
            bytes,
            len,
            config,
            out_file,
            out_result,
            nux_project_data_scripting::ProjectDataScriptProgramAdapter::shared(),
        )
    }
}

/// Register or update caller-authenticated enveloped RSTB shader bytes by name
/// directly on `file` with trusted native Metal MSL provenance used by
/// published product experiences.
///
/// This upper-leaf entrypoint is deliberately product-named. Baseline
/// [`nux_capi::nux_file_register_shader`] remains product-neutral and never
/// mints trusted native Metal MSL provenance. Works identically whether called
/// before or after [`nux_capi::nux_file_register_script`].
///
/// # Safety
///
/// The pointers and lengths must satisfy the same contract as
/// [`nux_capi::nux_file_register_shader`]. The caller must also establish that
/// the native shader payload was emitted by Nuxie's trusted exporter; a package
/// signature over arbitrary shader source is not sufficient.
#[cfg(all(feature = "apple-runtime", any(target_os = "ios", target_os = "macos")))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_product_file_register_shader(
    file: *mut nux_capi::NuxFile,
    name: nux_capi::NuxStringView,
    bytes: *const u8,
    len: usize,
) -> nux_capi::NuxStatus {
    unsafe {
        nux_capi::nux_file_register_shader_with_trusted_native_shaders(file, name, bytes, len)
    }
}
