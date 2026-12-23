#include "nux_machine.h"
#include "nux_product_extension.h"

#include <stddef.h>

int main(void) {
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
