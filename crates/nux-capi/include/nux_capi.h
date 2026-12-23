#ifndef NUX_CAPI_H
#define NUX_CAPI_H

/* Public umbrella header for the Nuxie runtime C ABI.
 *
 * Declarations live in nux_capi.generated.h, which is generated from the
 * Rust exports by cbindgen and byte-verified during every nux-capi build.
 *
 * LIFETIME AND OWNERSHIP CONTRACT
 *
 * SAFETY PRECONDITIONS
 *
 * Every non-NULL pointer must be valid and correctly aligned for its declared
 * pointee and for the complete synchronous call. Writable outputs must point
 * to initialized storage of the declared size, must not overlap each other or
 * live input storage, and borrowed byte/string ranges must remain readable for
 * their declared length. Violating these C pointer preconditions is undefined
 * caller behavior; status codes validate semantic errors, not arbitrary memory.
 *
 * 1. Except for NuxExecutor, every non-NULL handle is owned by the caller and
 *    must be passed exactly once to its matching `_free` function. Every
 *    `_free(NULL)` returns OK.
 *    Once `_free` passes validation and begins destruction it consumes the
 *    handle, including when a contained destructor panic returns RUNTIME_ERROR.
 *    WRONG_THREAD, REENTRANT_CALL, and HANDLE_MISMATCH do not consume it.
 *    Every later use of a consumed pointer (including a second free) is outside
 *    this API's contract. Registry validation is only a best-effort diagnostic
 *    and is not an ABA-safe stale-pointer capability.
 *    NuxExecutor instead uses retain/release: match every new or retain with
 *    one release, and retain a live reference throughout every borrowed call.
 *    Last release closes admission and drains accepted work asynchronously;
 *    use close followed by wait when synchronous teardown is required.
 * 2. File, artboard, player, state-machine, and renderer handles may be
 *    released in any order. An artboard occurrence retains its file;
 *    a player retains its artboard occurrence and creation-time renderer binding. A legacy
 *    state-machine operation that needs an artboard still requires the exact
 *    originating live artboard handle and reports HANDLE_MISMATCH otherwise.
 * 3. NuxStringView values borrow their documented owner unless their field is
 *    explicitly documented as process-static. Copy the bytes when a longer
 *    lifetime is needed; views are not NUL-terminated.
 * 4. Immutable NuxFont and reference-counted NuxExecutor handles are usable
 *    across threads. All other handles are affine to their creation thread. Use or free from another
 *    thread returns WRONG_THREAD without consuming the handle. Concurrent or
 *    callback-time reentrant use of affine handles returns REENTRANT_CALL
 *    without consuming them.
 * 5. nux_file_new_empty copies one NuxRenderCallbacks table and binds its
 *    Factory to the File before any occurrence exists. Its callback functions
 *    and user_data must remain valid until the File and every artboard/player
 *    retaining it are freed. nux_artboard_instance_draw uses that retained
 *    binding and accepts no replacement callback table. Calling back into an
 *    active occurrence from a renderer callback returns REENTRANT_CALL.
 * 6. Every caller-sized ABI-v5 struct must set struct_size. The unchanged value
 *    layouts retain their established NUX_*_V3_MIN_SIZE prefix names; a size
 *    below that prefix is rejected, while additive tail bytes from a larger
 *    caller are ignored and preserved. On return an output struct's
 *    struct_size is the size the runtime wrote, the smaller of the caller's
 *    and its own, so it never grows and a reused struct is never written past
 *    its end.
 * 7. NuxCapiResult owns its bounded diagnostic bytes. Diagnostic views borrow
 *    that result and expire when nux_capi_result_free succeeds.
 * 8. NuxPlayerStep input/pointer arrays and their input-name bytes are borrowed
 *    only for the synchronous call. NuxPlayerStepResult owns every returned
 *    event, property, state-change, pointer outcome, host command, flattened
 *    host value, and diagnostic. Indexed views expire when
 *    nux_player_step_result_free succeeds. Copy any command/value bytes before
 *    freeing the result or handing them to another thread or asynchronous
 *    task. Optional string fields use NULL+0 for absent and non-NULL+0 for
 *    authored present-empty.
 * 9. nux_player_step fully validates the bounded batch before mutation and
 *    executes under the shared artboard-occurrence gate. Reentrant access from
 *    any callback returns REENTRANT_CALL. An unexpected post-mutation failure
 *    rolls back pending external host effects and terminally poisons that
 *    occurrence; every later read, mutate, or draw fails with RUNTIME_ERROR,
 *    while matching frees remain allowed. On success, state-machine inputs and
 *    pointer events are applied in array order, pointer-authored events are
 *    copied before advancement-authored events, and host commands become
 *    observable only after commit in their script FIFO. Hosts that combine
 *    the separate arrays deliver authored events before host commands.
 * 10. On Android, nux_file_register_shader_with_trusted_wgsl is a separate,
 *    caller-asserted trust boundary for exporter-authored WGSL. It performs no
 *    signature verification: the product caller must first authenticate the
 *    signed release and establish that every shader came from the trusted
 *    exporter. nux_file_register_shader never grants authored-shader authority.
 *    Android product consumers define both NUX_CAPI_ANDROID_VULKAN and
 *    NUX_CAPI_ANDROID_AUTHORED_WGSL when compiling against a library built
 *    with the matching Cargo features.
 * 11. On Apple, NuxRenderer owns the exact Metal device and Factory domain;
 *    nux_file_new_empty_metal requires that renderer and binds the File
 *    to its current generation. The renderer never owns a CAMetalLayer or
 *    acquires a drawable. nux_renderer_copy_metal_device gives
 *    the caller Objective-C +1 ownership. A non-NULL AVAILABLE drawable is
 *    borrowed only for the synchronous render call. TIMEOUT and OCCLUDED are
 *    explicit caller-reported states and require a NULL drawable. A valid
 *    completion pair is consumed before later validation and runs exactly once
 *    on a system dispatch queue, never inline. A too-short operation prefix
 *    cannot transfer a callback that the runtime cannot safely read.
 * 12. Metal ownership is fixed at File creation, before the first draw. Another
 *    renderer returns HANDLE_MISMATCH. Detach/reattach advances the renderer
 *    generation, so every File/artboard/player created under the previous
 *    generation also returns HANDLE_MISMATCH. Recovery is a fresh File and
 *    player session through the reattached renderer; there is no domain-reset
 *    operation. The File retains its factory/domain after the public
 *    renderer handle is freed, but it cannot migrate to another generation.
 * 13. nux_renderer_render_player treats out_result as optional and failure-only:
 *    a supplied slot is cleared on entry, remains NULL on success, and owns one
 *    bounded diagnostic on failure. Renderer control APIs require out_result
 *    and publish one result on every outcome.
 * 14. Android Vulkan renderers support headless CPU export and Android-only
 *    surface attachment. CPU export returns an owned frame handle whose
 *    borrowed data is tightly packed, top-row-first RGBA8 UNORM with
 *    premultiplied alpha. The data pointer expires when
 *    nux_android_vulkan_frame_free succeeds. Resize preserves the renderer's
 *    durable domain and generation, so bound players remain valid. Surface
 *    attachment also preserves this domain and retains its ANativeWindow until
 *    detach, replacement, or renderer destruction. The caller must exclude other
 *    graphics producers and serialize all operations on the renderer thread.
 *    present_player transfers pixels on the GPU and returns SUBMITTED, PRESENTED,
 *    UNAVAILABLE, SUBOPTIMAL, or REATTACH. SUBMITTED retains the exact occurrence
 *    and revision: poll again with that occurrence without stepping it. Completion
 *    polls do not record another frame. Only PRESENTED and SUBOPTIMAL acknowledge
 *    the delivered revision. SUBOPTIMAL and REATTACH require reattachment; a
 *    suspended zero-extent surface returns REATTACH without delivering a frame.
 *    Polls retain surface resources; attachment, detach, and destruction drain
 *    outstanding native work. Detach before releasing the caller's window
 *    reference. CPU export remains available independently.
 *
 * PANIC SAFETY
 *
 * Shipping mobile binaries compile with abort-on-panic (`-Cpanic=abort` /
 * `-Cpanic=immediate-abort`) and enforce panic-freedom structurally across
 * FFI entry points (null pointers, invalid handles, and malformed inputs return
 * error status codes rather than panicking). In non-abort host/test builds
 * compiled with `-Cpanic=unwind`, exported entry points retain a panic
 * firewall so an unwind never crosses this ABI: status-returning calls report
 * NUX_STATUS_RUNTIME_ERROR, scalar or void calls return their documented safe
 * fallback, and a panic poisons an active handle/occurrence (later operations
 * fail with RUNTIME_ERROR while its matching free remains permitted unless
 * destruction itself panicked).
 */

#include "nux_capi.generated.h"

/* ABI-v3 prefixes. These use the last field that belongs to v3 so future
 * generated headers may append fields without changing the accepted prefix. */
#define NUX_RUNTIME_INFO_V3_MIN_SIZE                                      \
    (offsetof(NuxRuntimeInfo, source_revision) +                          \
     sizeof(((NuxRuntimeInfo*)0)->source_revision))
#define NUX_PLAYER_INFO_V3_MIN_SIZE                                       \
    (offsetof(NuxPlayerInfo, name) + sizeof(((NuxPlayerInfo*)0)->name))
#define NUX_CAPI_DIAGNOSTIC_VIEW_V3_MIN_SIZE                              \
    (offsetof(NuxCapiDiagnosticView, message) +                           \
     sizeof(((NuxCapiDiagnosticView*)0)->message))
#define NUX_RENDER_CALLBACKS_V3_MIN_SIZE                                  \
    (offsetof(NuxRenderCallbacks, modulate_opacity) +                     \
     sizeof(((NuxRenderCallbacks*)0)->modulate_opacity))
#define NUX_PLAYER_STEP_V3_MIN_SIZE                                       \
    (offsetof(NuxPlayerStep, elapsed_seconds) +                           \
     sizeof(((NuxPlayerStep*)0)->elapsed_seconds))
#define NUX_PLAYER_STEP_INFO_V3_MIN_SIZE                                  \
    (offsetof(NuxPlayerStepInfo, event_count) +                           \
     sizeof(((NuxPlayerStepInfo*)0)->event_count))
#define NUX_PLAYER_SCHEDULING_INFO_V3_MIN_SIZE                            \
    (offsetof(NuxPlayerSchedulingInfo, wake_deadline_monotonic_ns) +      \
     sizeof(((NuxPlayerSchedulingInfo*)0)->wake_deadline_monotonic_ns))
#define NUX_HOST_COMMAND_VIEW_V3_MIN_SIZE                                 \
    (offsetof(NuxHostCommandView, root_value_index) +                     \
     sizeof(((NuxHostCommandView*)0)->root_value_index))
#define NUX_HOST_VALUE_VIEW_V3_MIN_SIZE                                   \
    (offsetof(NuxHostValueView, child_count) +                            \
     sizeof(((NuxHostValueView*)0)->child_count))
#define NUX_HOST_VALUE_CHILD_VIEW_V3_MIN_SIZE                             \
    (offsetof(NuxHostValueChildView, value_index) +                       \
     sizeof(((NuxHostValueChildView*)0)->value_index))
#define NUX_PLAYER_STATE_CHANGE_VIEW_V3_MIN_SIZE                          \
    (offsetof(NuxPlayerStateChangeView, state_global_id) +                \
     sizeof(((NuxPlayerStateChangeView*)0)->state_global_id))
#define NUX_PLAYER_EVENT_VIEW_V3_MIN_SIZE                                 \
    (offsetof(NuxPlayerEventView, property_count) +                       \
     sizeof(((NuxPlayerEventView*)0)->property_count))
#define NUX_PLAYER_EVENT_PROPERTY_VIEW_V3_MIN_SIZE                        \
    (offsetof(NuxPlayerEventPropertyView, integer_value) +                \
     sizeof(((NuxPlayerEventPropertyView*)0)->integer_value))

#if defined(NUX_CAPI_APPLE_METAL) && defined(__APPLE__)
#define NUX_METAL_RENDER_OPERATION_V3_MIN_SIZE                            \
    (offsetof(NuxMetalRenderOperation, completion_callback) +             \
     sizeof(((NuxMetalRenderOperation*)0)->completion_callback))
#define NUX_RENDERER_OUTCOME_V3_MIN_SIZE                                  \
    (offsetof(NuxRendererOutcome, atomic_strategy_partitions) +           \
     sizeof(((NuxRendererOutcome*)0)->atomic_strategy_partitions))
#define NUX_RENDERER_INFO_V3_MIN_SIZE                                     \
    (offsetof(NuxRendererInfo, generation) +                              \
     sizeof(((NuxRendererInfo*)0)->generation))
#endif

#if defined(__cplusplus)
static_assert(NUX_RUNTIME_INFO_V3_MIN_SIZE <= sizeof(NuxRuntimeInfo),
              "NuxRuntimeInfo v3 prefix exceeds its layout");
static_assert(NUX_PLAYER_STEP_INFO_V3_MIN_SIZE <= sizeof(NuxPlayerStepInfo),
              "NuxPlayerStepInfo v3 prefix exceeds its layout");
#else
_Static_assert(NUX_RUNTIME_INFO_V3_MIN_SIZE <= sizeof(NuxRuntimeInfo),
               "NuxRuntimeInfo v3 prefix exceeds its layout");
_Static_assert(NUX_PLAYER_STEP_INFO_V3_MIN_SIZE <= sizeof(NuxPlayerStepInfo),
               "NuxPlayerStepInfo v3 prefix exceeds its layout");
#endif

/* Stable encodings used by the portable callback-renderer surface. Embedders
 * supply these per-primitive callbacks when they choose that rendering path. */
typedef enum NuxFillRule
{
    NUX_FILL_RULE_NON_ZERO = 0,
    NUX_FILL_RULE_EVEN_ODD = 1,
    NUX_FILL_RULE_CLOCKWISE = 2,
} NuxFillRule;

typedef enum NuxPathVerb
{
    NUX_PATH_VERB_MOVE = 0,
    NUX_PATH_VERB_LINE = 1,
    NUX_PATH_VERB_QUAD = 2,
    NUX_PATH_VERB_CUBIC = 4,
    NUX_PATH_VERB_CLOSE = 5,
} NuxPathVerb;

typedef enum NuxPaintStyle
{
    NUX_PAINT_STYLE_STROKE = 0,
    NUX_PAINT_STYLE_FILL = 1,
} NuxPaintStyle;

typedef enum NuxStrokeJoin
{
    NUX_STROKE_JOIN_MITER = 0,
    NUX_STROKE_JOIN_ROUND = 1,
    NUX_STROKE_JOIN_BEVEL = 2,
} NuxStrokeJoin;

typedef enum NuxStrokeCap
{
    NUX_STROKE_CAP_BUTT = 0,
    NUX_STROKE_CAP_ROUND = 1,
    NUX_STROKE_CAP_SQUARE = 2,
} NuxStrokeCap;

typedef enum NuxBlendMode
{
    NUX_BLEND_MODE_SRC_OVER = 3,
    NUX_BLEND_MODE_SCREEN = 14,
    NUX_BLEND_MODE_OVERLAY = 15,
    NUX_BLEND_MODE_DARKEN = 16,
    NUX_BLEND_MODE_LIGHTEN = 17,
    NUX_BLEND_MODE_COLOR_DODGE = 18,
    NUX_BLEND_MODE_COLOR_BURN = 19,
    NUX_BLEND_MODE_HARD_LIGHT = 20,
    NUX_BLEND_MODE_SOFT_LIGHT = 21,
    NUX_BLEND_MODE_DIFFERENCE = 22,
    NUX_BLEND_MODE_EXCLUSION = 23,
    NUX_BLEND_MODE_MULTIPLY = 24,
    NUX_BLEND_MODE_HUE = 25,
    NUX_BLEND_MODE_SATURATION = 26,
    NUX_BLEND_MODE_COLOR = 27,
    NUX_BLEND_MODE_LUMINOSITY = 28,
} NuxBlendMode;

typedef enum NuxImageWrap
{
    NUX_IMAGE_WRAP_CLAMP = 0,
    NUX_IMAGE_WRAP_REPEAT = 1,
    NUX_IMAGE_WRAP_MIRROR = 2,
} NuxImageWrap;

typedef enum NuxImageFilter
{
    NUX_IMAGE_FILTER_BILINEAR = 0,
    NUX_IMAGE_FILTER_NEAREST = 1,
} NuxImageFilter;

typedef enum NuxRenderBufferType
{
    NUX_RENDER_BUFFER_TYPE_INDEX = 0,
    NUX_RENDER_BUFFER_TYPE_VERTEX = 1,
} NuxRenderBufferType;

typedef enum NuxRenderBufferFlags
{
    NUX_RENDER_BUFFER_FLAGS_NONE = 0,
    NUX_RENDER_BUFFER_FLAGS_MAPPED_ONCE_AT_INITIALIZATION = 1,
} NuxRenderBufferFlags;

#endif /* NUX_CAPI_H */
