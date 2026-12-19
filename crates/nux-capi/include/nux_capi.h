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
 * 2. File, artboard, player, state-machine, view-model, and renderer handles may be
 *    released in any order. An artboard occurrence retains its imported file;
 *    a player retains its artboard occurrence and import-time renderer binding. A legacy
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
 * 5. NuxViewModelInstance retains its imported file and shared runtime graph.
 *    A handle returned by `_share` has the same stable identity and observes
 *    the same values. Generic file-level instances may bind to a compatible
 *    artboard from that file; legacy artboard-created instances retain their
 *    exact-occurrence restriction.
 * 6. nux_file_import copies one NuxRenderCallbacks table and binds its Factory
 *    to the imported File before any occurrence exists. Its callback functions
 *    and user_data must remain valid until the File and every artboard/player
 *    retaining it are freed. nux_artboard_instance_draw uses that retained
 *    binding and accepts no replacement callback table. Calling back into an
 *    active occurrence from a renderer callback returns REENTRANT_CALL.
 * 7. Every caller-sized ABI-v4 struct must set struct_size. The unchanged value
 *    layouts retain their established NUX_*_V3_MIN_SIZE prefix names; a size
 *    below that prefix is rejected, while additive tail bytes from a larger
 *    caller are ignored and preserved. On return an output struct's
 *    struct_size is the size the runtime wrote, the smaller of the caller's
 *    and its own, so it never grows and a reused struct is never written past
 *    its end.
 * 8. NuxCapiResult owns its bounded diagnostic bytes. Diagnostic views borrow
 *    that result and expire when nux_capi_result_free succeeds.
 * 9. NuxPlayerStep input/pointer arrays and their input-name bytes are borrowed
 *    only for the synchronous call. NuxPlayerStepResult owns every returned
 *    event, property, state-change, pointer outcome, host command, flattened
 *    host value, and diagnostic. Indexed views expire when
 *    nux_player_step_result_free succeeds. Copy any command/value bytes before
 *    freeing the result or handing them to another thread or asynchronous
 *    task. This includes every view-model change and its bytes_value/list-item
 *    views. Optional string fields use NULL+0 for absent and non-NULL+0 for
 *    authored present-empty.
 *    View-model change rows describe the explicitly bound graph and each
 *    global explicitly set on this player by the host, using each changed
 *    owner's instance identity. Default globals and nested-occurrence-local
 *    ViewModels participate in the bounded checkpoint and render invalidation
 *    but are not reported as unrelated root-subscription rows. Host mutations
 *    are reported in their mutation result, not repeated by a later step.
 * 10. nux_player_step fully validates the bounded batch before mutation and
 *    executes under the shared artboard-occurrence gate. With a nonempty host
 *    table or explicit global and no captured writes, quiet scene growth past
 *    the bound is reported by the next step as LIMIT_EXCEEDED before advancement,
 *    without poisoning; removing all tables and globals restores validation
 *    on the growing step. Reentrant access from
 *    any callback returns REENTRANT_CALL. An unexpected post-mutation failure
 *    rolls back pending external host effects and terminally poisons that
 *    occurrence; every later read, mutate, or draw fails with RUNTIME_ERROR,
 *    while matching frees remain allowed. On success, state-machine inputs and
 *    pointer events are applied in array order, pointer-authored events are
 *    copied before advancement-authored events, and host commands become
 *    observable only after commit in their script FIFO. Hosts that combine
 *    the separate arrays deliver authored events before host commands.
 * 11. nux_file_import_trusted_with_host_commands is an explicit trust boundary
 *    for the exact byte range passed to that call. Its caller-sized config and
 *    module name are copied synchronously. It installs no foreign callback;
 *    commands enqueue bounded owned values for the active player step.
 *    The configured command module also exposes set(root, path, value) for
 *    synchronous checked native writes. No additional module name is reserved;
 *    imports without a command module install no checked-write module.
 *    An accepted set returns true and no code, including a marking breach.
 *    A refused set returns false and the refusing rule's code.
 *    root is an empty string for the bound root or an explicitly set global's
 *    schema name, or a view model the script holds, such as
 *    context:viewModel() for its own Screen, when it is the bound root, a
 *    global, or reached from them through view-model properties and list
 *    items, asleep or awake; path is a slash-separated property path. The
 *    value must be a matching scalar or nil (clear). Invalid roots, paths, types, unavailable
 *    step context or exceeded limits raise a script error, not a refusal.
 *    The same module exposes setAll(writes): a list (keys 1..n, at most 4096)
 *    of {root, path, value} tables addressed as for set, where an absent value
 *    clears. The step checks the list against the installed rules as one
 *    replacement and applies every write or none; setAll returns true and no
 *    code, or false and the first refusing rule's code. setAll requires
 *    installed value rules or groups and raises without them, and raises on a
 *    malformed list before any write. The roots, paths and text values of one
 *    list may total at most 8 MiB; setAll raises as soon as it reads past
 *    that. Each write must name a different property, counting the paired
 *    marker that a value write also sets; a property named twice, even through
 *    another root or path, raises. listValues(root, path, property) returns
 *    property from every item of the list at path, in list order, as booleans,
 *    numbers and strings; it returns nil when path names a property that is
 *    not a list and raises on a null item.
 *    Arguments are consumed synchronously; no caller bytes are retained.
 *    Ordinary nux_file_import remains script-inert.
 *    On Android, nux_file_import_android_vulkan_with_trusted_wgsl and
 *    nux_file_register_shader_with_trusted_wgsl are separate,
 *    caller-asserted trust boundaries for exporter-authored WGSL. They perform no
 *    signature verification: the product caller must first authenticate the
 *    signed release and establish that every shader came from the trusted
 *    exporter. nux_file_import_android_vulkan and nux_file_register_shader never
 *    grant authored-shader authority. Both imports require the renderer whose
 *    retained Factory will own the File. Android product consumers define both
 *    NUX_CAPI_ANDROID_VULKAN and NUX_CAPI_ANDROID_AUTHORED_WGSL when compiling
 *    against a library built with the matching Cargo features.
 * 12. On Apple, NuxRenderer owns the exact Metal device and Factory domain;
 *    nux_file_import_metal requires that renderer and binds the imported File
 *    to its current generation. The renderer never owns a CAMetalLayer or
 *    acquires a drawable. nux_renderer_copy_metal_device gives
 *    the caller Objective-C +1 ownership. A non-NULL AVAILABLE drawable is
 *    borrowed only for the synchronous render call. TIMEOUT and OCCLUDED are
 *    explicit caller-reported states and require a NULL drawable. A valid
 *    completion pair is consumed before later validation and runs exactly once
 *    on a system dispatch queue, never inline. A too-short operation prefix
 *    cannot transfer a callback that the runtime cannot safely read.
 * 13. Metal ownership is fixed at import, before the first draw. Another
 *    renderer returns HANDLE_MISMATCH. Detach/reattach advances the renderer
 *    generation, so every File/artboard/player imported under the previous
 *    generation also returns HANDLE_MISMATCH. Recovery is a fresh import and
 *    player session through the reattached renderer; there is no domain-reset
 *    operation. The imported graph retains its factory/domain after the public
 *    renderer handle is freed, but it cannot migrate to another generation.
 * 14. nux_renderer_render_player treats out_result as optional and failure-only:
 *    a supplied slot is cleared on entry, remains NULL on success, and owns one
 *    bounded diagnostic on failure. Renderer control APIs require out_result
 *    and publish one result on every outcome.
 * 15. View-model catalogs and snapshots own all returned bytes and flat
 *    tables; indexed views remain valid until their catalog/snapshot is freed.
 *    Mutation input arrays and byte/string views are borrowed only for the
 *    synchronous call. Mutation-result code/message views borrow that result
 *    and expire when nux_view_model_mutation_result_free succeeds. Each
 *    mutation-result change view and its bytes_value/list-item views borrow
 *    that same result and expire with it. A failed batch reports
 *    applied_count=0 and leaves the live view-model graph
 *    observationally unchanged: exact retained cells/topology are restored
 *    and buffered dirt, listener, and binding notifications are discarded.
 *    Observer callbacks run only during final publication and are individually
 *    panic-isolated; a panicking observer falls back to ordinary dirt delivery
 *    and does not change a successfully committed batch into a failure.
 * 16. Asset hooks are borrowed only for the synchronous import call.
 *    Request byte/string views expire when their callback returns and callbacks
 *    must not call back into any nux-capi export. Every successful callback
 *    output whose struct_size covers a complete retain/release pair transfers
 *    ownership: the runtime calls retain exactly once before inspecting the
 *    buffer and release exactly once after copying or rejecting it.
 *    Failure/unknown outcomes with a complete readable pair are balanced the
 *    same way; short prefixes and incomplete pairs transfer no ownership and
 *    neither function is called. Zero-length data may be NULL. Rust preflights
 *    encoded dimensions and supplies the exact remaining per-item/aggregate
 *    decode ceiling before invoking the host. Decoded images must be RGBA8
 *    premultiplied-sRGB within every advertised bound.
 *    Canonical CPU pixels remain File-owned for that import session. A fresh
 *    import after renderer reattach invokes the configured hooks again and
 *    creates resources in the new exact Factory generation.
 * 17. Android Vulkan renderers support headless CPU export and Android-only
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
 * 18. Installed value rules run inside each step and view-model mutation.
 *    Refusing writes keep the last accepted value and its marker; marking
 *    writes land. Refusals are successful operation results, not failures,
 *    and never appear as committed change rows. Mutation applied_count counts
 *    only accepted writes. Rule reports are ordered by attempted write, then
 *    installer order, and borrow attempted bytes until their result is freed.
 *    A file without rules retains ordinary native behavior.
 * 19. Installed rule groups write a computed boolean and ordered lists of
 *    caller-authored rule codes/messages into ordinary view-model properties.
 *    Latest refusal rules come first, then kept-value failures, with installed
 *    order within each partition and no duplicates. An accepted write clears
 *    the latest refusal. The boolean follows only kept values.
 *    Install markers and rules before groups, before the first operation.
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
 * destruction itself panicked). Transactional view-model/text-run batches
 * restore the graph silently on unwind without poisoning healthy handles.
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
#define NUX_FILE_ASSET_DESCRIPTOR_VIEW_V3_MIN_SIZE                        \
    (offsetof(NuxFileAssetDescriptorView, required_provider_flags) +      \
     sizeof(((NuxFileAssetDescriptorView*)0)->required_provider_flags))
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
#define NUX_HOST_COMMAND_IMPORT_CONFIG_V3_MIN_SIZE                        \
    (offsetof(NuxHostCommandImportConfig, max_command_bytes_per_step) +   \
     sizeof(((NuxHostCommandImportConfig*)0)->max_command_bytes_per_step))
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
#define NUX_VIEW_MODEL_CATALOG_INFO_V3_MIN_SIZE                           \
    (offsetof(NuxViewModelCatalogInfo, enum_label_count) +                \
     sizeof(((NuxViewModelCatalogInfo*)0)->enum_label_count))
#define NUX_VIEW_MODEL_SCHEMA_VIEW_V3_MIN_SIZE                            \
    (offsetof(NuxViewModelSchemaView, is_global) +                        \
     sizeof(((NuxViewModelSchemaView*)0)->is_global))
#define NUX_VIEW_MODEL_PROPERTY_VIEW_V3_MIN_SIZE                          \
    (offsetof(NuxViewModelPropertyView, enum_label_count) +               \
     sizeof(((NuxViewModelPropertyView*)0)->enum_label_count))
#define NUX_VIEW_MODEL_AUTHORED_INSTANCE_VIEW_V3_MIN_SIZE                 \
    (offsetof(NuxViewModelAuthoredInstanceView, name) +                   \
     sizeof(((NuxViewModelAuthoredInstanceView*)0)->name))
#define NUX_VIEW_MODEL_SNAPSHOT_INFO_V3_MIN_SIZE                          \
    (offsetof(NuxViewModelSnapshotInfo, list_item_count) +                \
     sizeof(((NuxViewModelSnapshotInfo*)0)->list_item_count))
#define NUX_VIEW_MODEL_SNAPSHOT_INSTANCE_VIEW_V3_MIN_SIZE                 \
    (offsetof(NuxViewModelSnapshotInstanceView, value_count) +            \
     sizeof(((NuxViewModelSnapshotInstanceView*)0)->value_count))
#define NUX_VIEW_MODEL_SNAPSHOT_VALUE_VIEW_V3_MIN_SIZE                    \
    (offsetof(NuxViewModelSnapshotValueView, list_item_count) +           \
     sizeof(((NuxViewModelSnapshotValueView*)0)->list_item_count))
#define NUX_VIEW_MODEL_MUTATION_BATCH_V3_MIN_SIZE                         \
    (offsetof(NuxViewModelMutationBatch, mutation_count) +                \
     sizeof(((NuxViewModelMutationBatch*)0)->mutation_count))
#define NUX_VIEW_MODEL_MUTATION_RESULT_INFO_V3_MIN_SIZE                   \
    (offsetof(NuxViewModelMutationResultInfo, message) +                  \
     sizeof(((NuxViewModelMutationResultInfo*)0)->message))
#define NUX_VIEW_MODEL_CHANGE_VIEW_V3_MIN_SIZE                            \
    (offsetof(NuxViewModelChangeView, list_item_count) +                  \
     sizeof(((NuxViewModelChangeView*)0)->list_item_count))
#define NUX_TEXT_RUN_MUTATION_BATCH_V3_MIN_SIZE                           \
    (offsetof(NuxTextRunMutationBatch, mutation_count) +                  \
     sizeof(((NuxTextRunMutationBatch*)0)->mutation_count))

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

#if (defined(NUX_CAPI_APPLE_METAL) && defined(__APPLE__)) ||              \
    defined(NUX_CAPI_ANDROID_VULKAN)
#define NUX_RETAINED_BYTES_V3_MIN_SIZE                                    \
    (offsetof(NuxRetainedBytes, release) +                                \
     sizeof(((NuxRetainedBytes*)0)->release))
#define NUX_DECODED_IMAGE_V3_MIN_SIZE                                     \
    (offsetof(NuxDecodedImage, pixels) +                                  \
     sizeof(((NuxDecodedImage*)0)->pixels))
#define NUX_IMAGE_DECODE_REQUEST_V3_MIN_SIZE                              \
    (offsetof(NuxImageDecodeRequest, maximum_decoded_bytes) +             \
     sizeof(((NuxImageDecodeRequest*)0)->maximum_decoded_bytes))
#define NUX_EXTERNAL_ASSET_REQUEST_V3_MIN_SIZE                            \
    (offsetof(NuxExternalAssetRequest, file_extension) +                  \
     sizeof(((NuxExternalAssetRequest*)0)->file_extension))
#define NUX_ASSET_HOOKS_V3_MIN_SIZE                                      \
    (offsetof(NuxAssetHooks, maximum_total_decoded_image_bytes) +         \
     sizeof(((NuxAssetHooks*)0)->maximum_total_decoded_image_bytes))
#define NUX_FILE_IMPORT_CONFIG_V3_MIN_SIZE                                \
    (offsetof(NuxFileImportConfig, expected_asset_count) +                \
     sizeof(((NuxFileImportConfig*)0)->expected_asset_count))
#endif

#if defined(__cplusplus)
static_assert(NUX_FILE_ASSET_DESCRIPTOR_VIEW_V3_MIN_SIZE <=
              sizeof(NuxFileAssetDescriptorView),
              "NuxFileAssetDescriptorView v3 prefix exceeds its layout");
static_assert(NUX_VIEW_MODEL_CHANGE_VIEW_V3_MIN_SIZE <=
              sizeof(NuxViewModelChangeView),
              "NuxViewModelChangeView v3 prefix exceeds its layout");
#if (defined(NUX_CAPI_APPLE_METAL) && defined(__APPLE__)) ||              \
    defined(NUX_CAPI_ANDROID_VULKAN)
static_assert(NUX_FILE_IMPORT_CONFIG_V3_MIN_SIZE <=
              sizeof(NuxFileImportConfig),
              "NuxFileImportConfig v3 prefix exceeds its layout");
#endif
#else
_Static_assert(NUX_FILE_ASSET_DESCRIPTOR_VIEW_V3_MIN_SIZE <=
               sizeof(NuxFileAssetDescriptorView),
               "NuxFileAssetDescriptorView v3 prefix exceeds its layout");
_Static_assert(NUX_VIEW_MODEL_CHANGE_VIEW_V3_MIN_SIZE <=
               sizeof(NuxViewModelChangeView),
               "NuxViewModelChangeView v3 prefix exceeds its layout");
#if (defined(NUX_CAPI_APPLE_METAL) && defined(__APPLE__)) ||              \
    defined(NUX_CAPI_ANDROID_VULKAN)
_Static_assert(NUX_FILE_IMPORT_CONFIG_V3_MIN_SIZE <=
               sizeof(NuxFileImportConfig),
               "NuxFileImportConfig v3 prefix exceeds its layout");
#endif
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
