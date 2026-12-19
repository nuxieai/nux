#include "nux_machine.h"
#include "nux_product_extension.h"

#include <stddef.h>

int main(void) {
  NuxFile *file = NULL;
  NuxCapiResult *result = NULL;
  NuxStatus status =
      nux_product_file_import_configured(NULL, NULL, 0, NULL, &file, &result);
  if (status == NUX_STATUS_OK || file != NULL) {
    return 1;
  }
  if (result != NULL) {
    (void)nux_capi_result_free(result);
  }
  NuxStringView name = {.data = "scene", .len = 5};
  NuxStatus register_status =
      nux_product_file_register_shader(NULL, name, NULL, 0);
  if (register_status == NUX_STATUS_OK) {
    return 1;
  }
  if (nux_machine_session_free(NULL) != NUX_MACHINE_OK) {
    return 1;
  }
  return 0;
}
