/* Product-neutral Apple renderer C ABI smoke. The C program uses only the C
 * ABI (including the Objective-C C runtime) to configure a CAMetalLayer,
 * render a retained drawable from an empty-surface file, and exercise the
 * complete handle lifecycle.
 *
 * Usage: capi_metal_smoke
 */

#include "nux_capi_apple.h"

#include <CoreGraphics/CoreGraphics.h>
#include <dispatch/dispatch.h>
#include <objc/message.h>
#include <objc/runtime.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* MTLPixelFormatBGRA8Unorm's stable Objective-C ABI value. Metal's public
 * header is Objective-C-only, while this host intentionally remains C11. */
#define MTL_PIXEL_FORMAT_BGRA8_UNORM 80UL

#define CHECK(condition)                                                      \
    do                                                                        \
    {                                                                         \
        if (!(condition))                                                     \
        {                                                                     \
            fprintf(stderr, "capi-metal-smoke FAILED at %s:%d: %s\n",         \
                    __FILE__, __LINE__, #condition);                          \
            exit(1);                                                          \
        }                                                                     \
    } while (0)

static void free_result(NuxCapiResult* result, NuxStatus expected)
{
    CHECK(result != NULL);
    NuxStatus status = NUX_STATUS_RUNTIME_ERROR;
    CHECK(nux_capi_result_status(result, &status) == NUX_STATUS_OK);
    CHECK(status == expected);
    CHECK(nux_capi_result_free(result) == NUX_STATUS_OK);
}

typedef void* ObjcObject;

static ObjcObject send_object(ObjcObject receiver, const char* selector)
{
    return ((ObjcObject(*)(ObjcObject, SEL))objc_msgSend)(
        receiver, sel_registerName(selector));
}

static void send_object_argument(ObjcObject receiver,
                                 const char* selector,
                                 ObjcObject argument)
{
    ((void (*)(ObjcObject, SEL, ObjcObject))objc_msgSend)(
        receiver, sel_registerName(selector), argument);
}

static void send_unsigned_argument(ObjcObject receiver,
                                   const char* selector,
                                   unsigned long argument)
{
    ((void (*)(ObjcObject, SEL, unsigned long))objc_msgSend)(
        receiver, sel_registerName(selector), argument);
}

static void send_bool_argument(ObjcObject receiver,
                               const char* selector,
                               signed char argument)
{
    ((void (*)(ObjcObject, SEL, signed char))objc_msgSend)(
        receiver, sel_registerName(selector), argument);
}

static void send_size_argument(ObjcObject receiver,
                               const char* selector,
                               CGSize argument)
{
    ((void (*)(ObjcObject, SEL, CGSize))objc_msgSend)(
        receiver, sel_registerName(selector), argument);
}

static void send_void(ObjcObject receiver, const char* selector)
{
    ((void (*)(ObjcObject, SEL))objc_msgSend)(
        receiver, sel_registerName(selector));
}

static _Thread_local bool call_is_active;

typedef struct CompletionProbe
{
    dispatch_semaphore_t semaphore;
    atomic_bool called_inline;
    atomic_uint calls;
} CompletionProbe;

static void render_completed(void* context)
{
    CompletionProbe* probe = context;
    if (call_is_active)
    {
        atomic_store_explicit(&probe->called_inline, true, memory_order_release);
    }
    atomic_fetch_add_explicit(&probe->calls, 1, memory_order_release);
    dispatch_semaphore_signal(probe->semaphore);
}

/* The contract forbids invoking completion on the calling stack. A worker
 * may finish before the submitting thread returns; force that overlap here. */
static void check_completion_probe(void)
{
    CompletionProbe probe = {
        .semaphore = dispatch_semaphore_create(0),
        .called_inline = ATOMIC_VAR_INIT(false),
        .calls = ATOMIC_VAR_INIT(0),
    };
    CHECK(probe.semaphore != NULL);
    call_is_active = true;
    render_completed(&probe);
    CHECK(dispatch_semaphore_wait(probe.semaphore, DISPATCH_TIME_NOW) == 0);
    CHECK(atomic_load_explicit(&probe.called_inline, memory_order_acquire));
    CHECK(atomic_load_explicit(&probe.calls, memory_order_acquire) == 1);

    atomic_store_explicit(&probe.called_inline, false, memory_order_release);
    atomic_store_explicit(&probe.calls, 0, memory_order_release);
    dispatch_async_f(
        dispatch_get_global_queue(DISPATCH_QUEUE_PRIORITY_DEFAULT, 0),
        &probe, render_completed);
    CHECK(dispatch_semaphore_wait(
              probe.semaphore,
              dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) == 0);
    CHECK(!atomic_load_explicit(&probe.called_inline, memory_order_acquire));
    CHECK(atomic_load_explicit(&probe.calls, memory_order_acquire) == 1);
    call_is_active = false;
    dispatch_release(probe.semaphore);
}

int main(int argc, char** argv)
{
    (void)argv;
    CHECK(argc == 1);
    check_completion_probe();

    NuxRenderer* renderer = NULL;
    NuxCapiResult* result = NULL;
    CHECK(nux_renderer_new_metal(4, 3, &renderer, &result) == NUX_STATUS_OK);
    free_result(result, NUX_STATUS_OK);

    NuxFile* file = NULL;
    result = NULL;
    CHECK(nux_file_new_empty_metal(renderer, 4.0f, 3.0f, &file, &result) ==
          NUX_STATUS_OK);
    free_result(result, NUX_STATUS_OK);

    NuxArtboardInstance* artboard = NULL;
    CHECK(nux_artboard_instance_new(file, 0, &artboard) == NUX_STATUS_OK);
    NuxPlayer* player = NULL;
    CHECK(nux_player_new_static(artboard, &player) == NUX_STATUS_OK);

    NuxPlayerStep initial_step = {
        .struct_size = sizeof(NuxPlayerStep),
        .elapsed_seconds = 0.0f,
    };
    NuxPlayerStepResult* initial_result = NULL;
    CHECK(nux_player_step(player, &initial_step, &initial_result) ==
          NUX_STATUS_OK);
    CHECK(nux_player_step_result_free(initial_result) == NUX_STATUS_OK);
    CHECK(nux_file_free(file) == NUX_STATUS_OK);
    CHECK(nux_artboard_instance_free(artboard) == NUX_STATUS_OK);

    void* device = NULL;
    result = NULL;
    CHECK(nux_renderer_copy_metal_device(renderer, &device, &result) ==
          NUX_STATUS_OK);
    free_result(result, NUX_STATUS_OK);
    CHECK(device != NULL);

    ObjcObject layer_class = (ObjcObject)objc_getClass("CAMetalLayer");
    CHECK(layer_class != NULL);
    ObjcObject layer = send_object(layer_class, "layer");
    CHECK(layer != NULL);
    send_object_argument(layer, "setDevice:", device);
    send_unsigned_argument(
        layer, "setPixelFormat:", MTL_PIXEL_FORMAT_BGRA8_UNORM);
    send_bool_argument(layer, "setFramebufferOnly:", 1);
    send_size_argument(layer, "setDrawableSize:", CGSizeMake(4.0, 3.0));
    send_unsigned_argument(layer, "setMaximumDrawableCount:", 2);
    send_bool_argument(layer, "setAllowsNextDrawableTimeout:", 1);
    send_void(device, "release");

    ObjcObject drawable = send_object(layer, "nextDrawable");
    CHECK(drawable != NULL);
    drawable = send_object(drawable, "retain");
    CHECK(drawable != NULL);
    CompletionProbe completion = {
        .semaphore = dispatch_semaphore_create(0),
        .called_inline = ATOMIC_VAR_INIT(false),
        .calls = ATOMIC_VAR_INIT(0),
    };
    CHECK(completion.semaphore != NULL);
    NuxMetalRenderOperation operation = {
        .struct_size = sizeof(NuxMetalRenderOperation),
        .drawable_state = NUX_METAL_DRAWABLE_STATE_AVAILABLE,
        .drawable = drawable,
        .clear_color = 0xff112233,
        .completion_context = &completion,
        .completion_callback = render_completed,
    };
    NuxRendererOutcome outcome = {.struct_size = sizeof(NuxRendererOutcome)};
    result = (NuxCapiResult*)1;
    call_is_active = true;
    CHECK(nux_renderer_render_player(
              renderer, player, &operation, &outcome, &result) == NUX_STATUS_OK);
    call_is_active = false;
    send_void(drawable, "release");
    CHECK(result == NULL);
    CHECK(outcome.disposition == NUX_RENDERER_DISPOSITION_PRESENTED);
    CHECK(dispatch_semaphore_wait(
              completion.semaphore,
              dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) == 0);
    CHECK(atomic_load_explicit(&completion.calls, memory_order_acquire) == 1);
    CHECK(!atomic_load_explicit(
        &completion.called_inline, memory_order_acquire));
    dispatch_release(completion.semaphore);

    result = NULL;
    CHECK(nux_renderer_resize(renderer, 0, 0, &outcome, &result) == NUX_STATUS_OK);
    free_result(result, NUX_STATUS_OK);
    CHECK(outcome.disposition == NUX_RENDERER_DISPOSITION_SKIPPED_ZERO_SIZE);
    result = NULL;
    CHECK(nux_renderer_detach(renderer, &outcome, &result) == NUX_STATUS_OK);
    free_result(result, NUX_STATUS_OK);
    result = NULL;
    CHECK(nux_renderer_reattach(renderer, 4, 3, &outcome, &result) == NUX_STATUS_OK);
    free_result(result, NUX_STATUS_OK);
    CHECK(outcome.disposition == NUX_RENDERER_DISPOSITION_RECREATED);

    CHECK(nux_renderer_free(renderer) == NUX_STATUS_OK);
    CHECK(nux_player_free(player) == NUX_STATUS_OK);
    puts("capi-metal-smoke ok");
    return 0;
}
