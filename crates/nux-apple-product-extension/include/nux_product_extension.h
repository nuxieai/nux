#ifndef NUX_PRODUCT_EXTENSION_H
#define NUX_PRODUCT_EXTENSION_H

#include "nux_capi_apple.h"

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Register or update caller-authenticated enveloped RSTB shader bytes by name
 * directly on `file` with trusted native Metal MSL provenance used by
 * published product experiences.
 *
 * This function performs no package or signature verification and grants
 * native Metal MSL provenance without re-verifying the shader's origin. The
 * caller must verify that the exact shader payload was emitted by Nuxie's
 * trusted exporter before selecting this entrypoint; a package signature alone
 * over arbitrary shader source is not sufficient.
 *
 * Pointer, lifetime, and status semantics are identical to
 * nux_file_register_shader. Works identically whether called before or after
 * nux_file_register_script.
 */
NuxStatus nux_product_file_register_shader(NuxFile *file,
                                           NuxStringView name,
                                           const uint8_t *bytes,
                                           size_t len);

#ifdef __cplusplus
}
#endif

#endif /* NUX_PRODUCT_EXTENSION_H */
