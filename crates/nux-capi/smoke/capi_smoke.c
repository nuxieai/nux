/* C smoke test for the nux-capi embed loop:
 * empty surface -> artboard instance -> default player -> driver/commands ->
 * step -> draw through a render-callback vtable.
 *
 * Usage: capi_smoke
 * Exits 0 and prints "capi-smoke ok" on success.
 */

#include "nux_capi.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CHECK(condition)                                                      \
    do                                                                        \
    {                                                                         \
        if (!(condition))                                                     \
        {                                                                     \
            fprintf(stderr,                                                   \
                    "capi-smoke FAILED at %s:%d: %s\n",                       \
                    __FILE__,                                                 \
                    __LINE__,                                                 \
                    #condition);                                              \
            exit(1);                                                          \
        }                                                                     \
    } while (0)

typedef struct SmokeCounters
{
    uint64_t next_handle;
    size_t made;
    size_t released;
    size_t draw_paths;
    size_t saves;
    size_t restores;
} SmokeCounters;

static uint64_t smoke_make_render_path(void* user_data,
                                       const NuxRawPathView* path,
                                       uint8_t fill_rule)
{
    SmokeCounters* counters = (SmokeCounters*)user_data;
    (void)fill_rule;
    CHECK(path != NULL);
    CHECK(path->verb_count == 0 || path->verbs != NULL);
    CHECK(path->point_count == 0 || path->points != NULL);
    counters->made += 1;
    return ++counters->next_handle;
}

static uint64_t smoke_make_handle(void* user_data)
{
    SmokeCounters* counters = (SmokeCounters*)user_data;
    counters->made += 1;
    return ++counters->next_handle;
}

static void smoke_release(void* user_data, uint64_t handle)
{
    SmokeCounters* counters = (SmokeCounters*)user_data;
    CHECK(handle != 0);
    counters->released += 1;
}

static void smoke_draw_path(void* user_data, uint64_t path, uint64_t paint)
{
    SmokeCounters* counters = (SmokeCounters*)user_data;
    CHECK(path != 0);
    CHECK(paint != 0);
    counters->draw_paths += 1;
}

static void smoke_save(void* user_data)
{
    ((SmokeCounters*)user_data)->saves += 1;
}

static void smoke_restore(void* user_data)
{
    ((SmokeCounters*)user_data)->restores += 1;
}

/* A host driver that writes the artboard's width once, then nothing, and
 * checks what a turn may and may not do. */
typedef struct SmokeDriver
{
    NuxPlayer* player;
    size_t rounds;
    size_t round_zeroes;
    size_t releases;
    size_t reports;
    NuxSceneWriter* last_writer;
} SmokeDriver;

#define SMOKE_WIDTH_PROPERTY_KEY 7
/* LayoutComponentBase::clipPropertyKey. */
#define SMOKE_CLIP_PROPERTY_KEY 196
#define SMOKE_TYPE_LAYOUT_COMPONENT 409
#define SMOKE_TYPE_SHAPE 3
#define SMOKE_TYPE_RECTANGLE 7
#define SMOKE_TYPE_SOLID_COLOR 18
#define SMOKE_TYPE_FILL 20
#define SMOKE_PROP_NODE_X 13
#define SMOKE_PROP_NODE_Y 14
#define SMOKE_PROP_PATH_WIDTH 20
#define SMOKE_PROP_PATH_HEIGHT 21
#define SMOKE_PROP_SOLID_COLOR_VALUE 37

static void smoke_put(uint8_t* at, uint64_t value, size_t size)
{
    for (size_t i = 0; i < size; i++)
    {
        at[i] = (uint8_t)(value >> (8 * i));
    }
}

static size_t smoke_append_create(uint8_t* out,
                                  size_t offset,
                                  uint64_t id,
                                  uint16_t kind,
                                  uint32_t parent_kind,
                                  uint64_t parent_val)
{
    /* Header (8) + id (8) + kind (2) + pad (2) + parent ref (12) + after ref (12). */
    const size_t record_length = 44;
    uint8_t* r = out + offset;
    memset(r, 0, record_length);
    smoke_put(r, NUX_SCENE_COMMAND_TAG_CREATE, 2);
    smoke_put(r + 4, record_length, 4);
    smoke_put(r + 8, id, 8);
    smoke_put(r + 16, kind, 2);
    smoke_put(r + 20, parent_kind, 4);
    smoke_put(r + 24, parent_val, 8);
    smoke_put(r + 32, NUX_SCENE_COMMAND_OBJECT_NONE, 4);
    return offset + record_length;
}

static size_t smoke_append_set4(uint8_t* out,
                                size_t offset,
                                uint32_t target_kind,
                                uint64_t target_val,
                                uint16_t key,
                                uint8_t value_kind,
                                uint32_t bits)
{
    const size_t record_length = 28;
    uint8_t* r = out + offset;
    memset(r, 0, record_length);
    smoke_put(r, NUX_SCENE_COMMAND_TAG_SET, 2);
    smoke_put(r + 4, record_length, 4);
    smoke_put(r + 8, target_kind, 4);
    smoke_put(r + 12, target_val, 8);
    smoke_put(r + 20, key, 2);
    r[22] = value_kind;
    smoke_put(r + 24, bits, 4);
    return offset + record_length;
}

static uint32_t smoke_f32_bits(float value)
{
    uint32_t bits = 0;
    memcpy(&bits, &value, sizeof bits);
    return bits;
}

/* Populate a solid-filled rectangle under root artboard 0 so draw callbacks
 * render real paths and paint objects. */
static size_t smoke_solid_rect_batch(uint8_t* out, size_t cap)
{
    size_t len = NUX_SCENE_COMMAND_BUFFER_HEADER_SIZE;
    memset(out, 0, len);
    smoke_put(out, NUX_SCENE_COMMAND_BUFFER_MAGIC, 4);
    smoke_put(out + 4, NUX_SCENE_COMMAND_BUFFER_REVISION, 2);
    smoke_put(out + 16, NUX_SCENE_COMMAND_SCHEMA_DIGEST, 8);

    len = smoke_append_create(out, len, 1, SMOKE_TYPE_LAYOUT_COMPONENT,
                              NUX_SCENE_COMMAND_OBJECT_LOADED, 0);
    len = smoke_append_create(out, len, 2, SMOKE_TYPE_SHAPE,
                              NUX_SCENE_COMMAND_OBJECT_ID, 1);
    len = smoke_append_set4(out, len, NUX_SCENE_COMMAND_OBJECT_ID, 2,
                            SMOKE_PROP_NODE_X, NUX_SCENE_COMMAND_VALUE_NUMBER,
                            smoke_f32_bits(160.0f));
    len = smoke_append_set4(out, len, NUX_SCENE_COMMAND_OBJECT_ID, 2,
                            SMOKE_PROP_NODE_Y, NUX_SCENE_COMMAND_VALUE_NUMBER,
                            smoke_f32_bits(120.0f));
    len = smoke_append_create(out, len, 3, SMOKE_TYPE_RECTANGLE,
                              NUX_SCENE_COMMAND_OBJECT_ID, 2);
    len = smoke_append_set4(out, len, NUX_SCENE_COMMAND_OBJECT_ID, 3,
                            SMOKE_PROP_PATH_WIDTH,
                            NUX_SCENE_COMMAND_VALUE_NUMBER,
                            smoke_f32_bits(120.0f));
    len = smoke_append_set4(out, len, NUX_SCENE_COMMAND_OBJECT_ID, 3,
                            SMOKE_PROP_PATH_HEIGHT,
                            NUX_SCENE_COMMAND_VALUE_NUMBER,
                            smoke_f32_bits(80.0f));
    len = smoke_append_create(out, len, 4, SMOKE_TYPE_FILL,
                              NUX_SCENE_COMMAND_OBJECT_ID, 2);
    len = smoke_append_create(out, len, 5, SMOKE_TYPE_SOLID_COLOR,
                              NUX_SCENE_COMMAND_OBJECT_ID, 4);
    len = smoke_append_set4(out, len, NUX_SCENE_COMMAND_OBJECT_ID, 5,
                            SMOKE_PROP_SOLID_COLOR_VALUE,
                            NUX_SCENE_COMMAND_VALUE_COLOR, 0xff22aa55u);
    CHECK(len <= cap);
    smoke_put(out + 8, len, 8);
    return len;
}

/* A command buffer of one Set of the artboard (loaded object 0): `key` to
 * the 4-byte value `bits` of `kind`, little-endian as the format writes
 * it. */
static size_t smoke_set_batch(uint8_t* out,
                              uint16_t key,
                              uint8_t kind,
                              uint32_t bits)
{
    /* A record header (8), an object reference (kind 4, value 8), the
     * property key (2), the value kind and a reserved byte (2), the value
     * (4). */
    const size_t record_length = 28;
    const size_t length = NUX_SCENE_COMMAND_BUFFER_HEADER_SIZE + record_length;
    memset(out, 0, length);
    smoke_put(out, NUX_SCENE_COMMAND_BUFFER_MAGIC, 4);
    smoke_put(out + 4, NUX_SCENE_COMMAND_BUFFER_REVISION, 2);
    smoke_put(out + 8, length, 8);
    smoke_put(out + 16, NUX_SCENE_COMMAND_SCHEMA_DIGEST, 8);
    uint8_t* record = out + NUX_SCENE_COMMAND_BUFFER_HEADER_SIZE;
    smoke_put(record, NUX_SCENE_COMMAND_TAG_SET, 2);
    smoke_put(record + 4, record_length, 4);
    smoke_put(record + 8, NUX_SCENE_COMMAND_OBJECT_LOADED, 4);
    smoke_put(record + 12, 0, 8);
    smoke_put(record + 20, key, 2);
    record[22] = kind;
    smoke_put(record + 24, bits, 4);
    return length;
}

/* A batch of one Set: the artboard's width to 321. */
static size_t smoke_width_batch(uint8_t* out)
{
    float width = 321.0f;
    uint32_t bits;
    memcpy(&bits, &width, sizeof bits);
    return smoke_set_batch(out, SMOKE_WIDTH_PROPERTY_KEY,
                           NUX_SCENE_COMMAND_VALUE_NUMBER, bits);
}

/* A batch of commands in a round: a valid one applies and its receipt reads
 * back; a malformed one is refused whole, naming its byte; a call with no
 * outcome applies nothing. */
static void smoke_apply_commands(NuxSceneWriter* writer,
                                 const NuxSceneObject* artboard)
{
    uint8_t batch[64];
    size_t length = smoke_width_batch(batch);
    NuxSceneCommandOutcome outcome = {.struct_size =
                                          sizeof(NuxSceneCommandOutcome)};
    CHECK(nux_scene_writer_apply_commands(writer, artboard, batch, length,
                                          NULL) == NUX_STATUS_NULL_ARGUMENT);
    CHECK(nux_scene_writer_apply_commands(writer, artboard, batch, length,
                                          &outcome) == NUX_STATUS_OK);
    CHECK(outcome.refusal == NUX_SCENE_COMMAND_REFUSAL_NONE);
    CHECK(outcome.created_count == 0);
    CHECK(outcome.dropped_count == 0);
    CHECK(outcome.moved_count == 0);

    uint8_t clip_batch[64];
    size_t clip_length = smoke_set_batch(clip_batch, SMOKE_CLIP_PROPERTY_KEY,
                                         NUX_SCENE_COMMAND_VALUE_BOOL, 0);
    outcome = (NuxSceneCommandOutcome){.struct_size =
                                           sizeof(NuxSceneCommandOutcome)};
    CHECK(nux_scene_writer_apply_commands(writer, artboard, clip_batch,
                                          clip_length, &outcome) ==
          NUX_STATUS_OK);
    CHECK(outcome.refusal == NUX_SCENE_COMMAND_REFUSAL_NONE);
    CHECK(outcome.created_count == 0);

    uint8_t rect_batch[512];
    size_t rect_length = smoke_solid_rect_batch(rect_batch, sizeof rect_batch);
    outcome = (NuxSceneCommandOutcome){.struct_size =
                                           sizeof(NuxSceneCommandOutcome)};
    CHECK(nux_scene_writer_apply_commands(writer, artboard, rect_batch,
                                          rect_length, &outcome) ==
          NUX_STATUS_OK);
    CHECK(outcome.refusal == NUX_SCENE_COMMAND_REFUSAL_NONE);
    CHECK(outcome.created_count == 5);

    batch[0] = 'X';
    outcome = (NuxSceneCommandOutcome){.struct_size =
                                           sizeof(NuxSceneCommandOutcome)};
    CHECK(nux_scene_writer_apply_commands(writer, artboard, batch, length,
                                          &outcome) ==
          NUX_STATUS_INVALID_ARGUMENT);
    CHECK(outcome.refusal == NUX_SCENE_COMMAND_REFUSAL_BUFFER);
    CHECK(outcome.has_byte_offset);
    CHECK(outcome.byte_offset == 0);
    CHECK(outcome.reason.len > 0 && outcome.reason.data != NULL);
}

static NuxStatus smoke_drive(void* context,
                             const NuxPlayerDriverRound* round,
                             NuxSceneWriter* writer)
{
    SmokeDriver* driver = (SmokeDriver*)context;
    CHECK(round != NULL);
    CHECK(writer != NULL);
    CHECK(round->struct_size >= sizeof(NuxPlayerDriverRound));
    CHECK(round->index < NUX_PLAYER_DRIVER_MAX_ROUNDS);
    if (round->index == 0)
    {
        driver->round_zeroes += 1;
    }
    driver->rounds += 1;
    driver->last_writer = writer;
    for (size_t i = 0; i < round->report_count; i++)
    {
        const NuxPlayerDriverReport* report =
            (const NuxPlayerDriverReport*)((const char*)round->reports +
                                           i * round->report_stride);
        CHECK(report->struct_size >= sizeof(NuxPlayerDriverReport));
        CHECK(report->path_len == 0 || report->path != NULL);
        driver->reports += 1;
    }

    /* The player is inside its step: it refuses another step and a driver
     * change until the turn ends. */
    NuxPlayerStep nested_step = {.struct_size = sizeof(NuxPlayerStep)};
    NuxPlayerStepResult* nested = NULL;
    CHECK(nux_player_step(driver->player, &nested_step, &nested) ==
          NUX_STATUS_REENTRANT_CALL);
    CHECK(nux_player_step_result_free(nested) == NUX_STATUS_OK);
    CHECK(nux_player_driver_clear(driver->player) == NUX_STATUS_REENTRANT_CALL);

    NuxSceneObject artboard = {.struct_size = sizeof(NuxSceneObject),
                               .local_id = 0};
    NuxSceneObject missing = {.struct_size = sizeof(NuxSceneObject),
                              .local_id = 1000000};
    CHECK(nux_scene_writer_set_number(writer, &missing,
                                      SMOKE_WIDTH_PROPERTY_KEY, 1.0f, NULL) ==
          NUX_STATUS_NOT_FOUND);
    NuxStringView text = {.data = "x", .len = 1};
    CHECK(nux_scene_writer_set_text(writer, &artboard,
                                    SMOKE_WIDTH_PROPERTY_KEY, text, NULL) ==
          NUX_STATUS_INVALID_ARGUMENT);
    if (round->index == 0)
    {
        bool changed = false;
        CHECK(nux_scene_writer_set_number(writer, &artboard,
                                          SMOKE_WIDTH_PROPERTY_KEY, 321.0f,
                                          &changed) == NUX_STATUS_OK);
        CHECK(changed == (driver->round_zeroes == 1));
    }
    if (round->index == 0 && driver->round_zeroes == 1)
    {
        smoke_apply_commands(writer, &artboard);
    }
    return NUX_STATUS_OK;
}

static void smoke_release_driver(void* context)
{
    ((SmokeDriver*)context)->releases += 1;
}

static int run_smoke(int argc, char** argv)
{
    (void)argv;
    if (argc != 1)
    {
        fprintf(stderr, "usage: capi_smoke\n");
        return 1;
    }

    CHECK(nux_capi_abi_version() == NUX_CAPI_ABI_VERSION);
    CHECK(nux_capi_require_abi(NUX_CAPI_ABI_VERSION) == NUX_STATUS_OK);
    CHECK(nux_capi_require_abi(NUX_CAPI_ABI_VERSION + 1) ==
          NUX_STATUS_ABI_MISMATCH);
    NuxRuntimeInfo runtime_info = {.struct_size = sizeof(NuxRuntimeInfo)};
    CHECK(nux_capi_runtime_info(&runtime_info) == NUX_STATUS_OK);
    CHECK(runtime_info.abi_version == NUX_CAPI_ABI_VERSION);
    CHECK(runtime_info.runtime_version.data != NULL);
    CHECK(runtime_info.runtime_version.len > 0);
    CHECK(runtime_info.source_revision.data != NULL);
    CHECK(runtime_info.source_revision.len > 0);
    CHECK(NUX_HOST_COMMAND_VIEW_V3_MIN_SIZE <= sizeof(NuxHostCommandView));
    CHECK(NUX_HOST_VALUE_VIEW_V3_MIN_SIZE <= sizeof(NuxHostValueView));
    CHECK(NUX_HOST_VALUE_CHILD_VIEW_V3_MIN_SIZE <=
          sizeof(NuxHostValueChildView));

    SmokeCounters counters;
    memset(&counters, 0, sizeof(counters));

    NuxRenderCallbacks callbacks;
    memset(&callbacks, 0, sizeof(callbacks));
    callbacks.struct_size = sizeof(callbacks);
    callbacks.user_data = &counters;
    callbacks.make_render_path = smoke_make_render_path;
    callbacks.make_empty_render_path = smoke_make_handle;
    callbacks.make_render_paint = smoke_make_handle;
    callbacks.release_render_path = smoke_release;
    callbacks.release_render_paint = smoke_release;
    callbacks.release_render_shader = smoke_release;
    callbacks.draw_path = smoke_draw_path;
    callbacks.save = smoke_save;
    callbacks.restore = smoke_restore;

    NuxFile* file = NULL;
    CHECK(nux_file_new_empty(320.0f, 240.0f, &callbacks, &file) ==
          NUX_STATUS_OK);
    CHECK(file != NULL);

    size_t artboard_count = 0;
    CHECK(nux_file_artboard_count(file, &artboard_count) == NUX_STATUS_OK);
    CHECK(artboard_count == 1);

    NuxStringView artboard_name = {NULL, 0};
    CHECK(nux_file_artboard_name(file, 0, &artboard_name) == NUX_STATUS_OK);
    CHECK(artboard_name.len == strlen("main"));
    CHECK(memcmp(artboard_name.data, "main", artboard_name.len) == 0);

    size_t state_machine_count = 0;
    CHECK(nux_file_artboard_state_machine_count(file, 0, &state_machine_count) ==
          NUX_STATUS_OK);
    CHECK(state_machine_count == 1);

    NuxStringView state_machine_name = {NULL, 0};
    CHECK(nux_file_artboard_state_machine_name(file, 0, 0, &state_machine_name) ==
          NUX_STATUS_OK);
    CHECK(state_machine_name.len == strlen("main"));
    CHECK(memcmp(state_machine_name.data, "main", state_machine_name.len) == 0);

    size_t animation_count = 1;
    CHECK(nux_file_artboard_animation_count(file, 0, &animation_count) ==
          NUX_STATUS_OK);
    CHECK(animation_count == 0);

    NuxArtboardInstance* instance = NULL;
    CHECK(nux_artboard_instance_new(file, 0, &instance) == NUX_STATUS_OK);
    CHECK(instance != NULL);

    NuxStateMachineInstance* state_machine = NULL;
    CHECK(nux_state_machine_instance_new_default(instance, &state_machine) ==
          NUX_STATUS_NOT_FOUND);
    CHECK(state_machine == NULL);
    CHECK(nux_state_machine_instance_pointer_down(
              NULL, NULL, 0.0f, 0.0f, NULL) == NUX_STATUS_NULL_ARGUMENT);

    NuxPlayer* player = NULL;
    NuxCapiResult* player_result = NULL;
    CHECK(nux_player_new_default_with_result(instance, &player, &player_result) ==
          NUX_STATUS_OK);
    CHECK(player != NULL);
    CHECK(player_result != NULL);
    CHECK(nux_capi_result_free(player_result) == NUX_STATUS_OK);
    NuxPlayerInfo player_info = {.struct_size = sizeof(NuxPlayerInfo)};
    CHECK(nux_player_info(player, &player_info) == NUX_STATUS_OK);
    CHECK(player_info.kind == NUX_PLAYER_KIND_STATE_MACHINE);
    CHECK(player_info.name.len == strlen("main"));
    CHECK(memcmp(player_info.name.data, "main", player_info.name.len) == 0);
    CHECK(nux_player_trust_pointer_times(NULL) == NUX_STATUS_NULL_ARGUMENT);
    CHECK(nux_player_set_reduce_motion(player, 1) == NUX_STATUS_OK);
    CHECK(nux_player_set_reduce_motion(player, 0) == NUX_STATUS_OK);
    CHECK(nux_player_set_reduce_motion(player, 2) == NUX_STATUS_INVALID_ARGUMENT);
    CHECK(nux_player_set_reduce_motion(NULL, 1) == NUX_STATUS_NULL_ARGUMENT);
    CHECK(nux_player_set_drag_start_distance(player, 10.0f) == NUX_STATUS_OK);
    CHECK(nux_player_set_drag_start_distance(player, 0.0f) == NUX_STATUS_OK);
    CHECK(nux_player_set_drag_start_distance(player, 4.0f) == NUX_STATUS_OK);
    CHECK(nux_player_set_drag_start_distance(player, -1.0f) == NUX_STATUS_INVALID_ARGUMENT);
    CHECK(nux_player_set_drag_start_distance(player, NAN) == NUX_STATUS_INVALID_ARGUMENT);
    CHECK(nux_player_set_drag_start_distance(player, INFINITY) == NUX_STATUS_INVALID_ARGUMENT);
    CHECK(nux_player_set_drag_start_distance(player, -INFINITY) == NUX_STATUS_INVALID_ARGUMENT);
    CHECK(nux_player_set_drag_start_distance(NULL, 10.0f) == NUX_STATUS_NULL_ARGUMENT);

    NuxPlayerStep player_step = {
        .struct_size = sizeof(NuxPlayerStep),
        .elapsed_seconds = 0.016f,
    };
    CHECK(nux_player_enable_semantics(player) == NUX_STATUS_OK);
    NuxPlayerStepResult* step_result = NULL;
    CHECK(nux_player_step(player, &player_step, &step_result) == NUX_STATUS_OK);
    CHECK(step_result != NULL);
    NuxPlayerStepInfo step_info = {.struct_size = sizeof(NuxPlayerStepInfo)};
    CHECK(nux_player_step_result_info(step_result, &step_info) == NUX_STATUS_OK);
    CHECK(step_info.pointer_result_count == 0);
    NuxPlayerSchedulingInfo scheduling = {
        .struct_size = sizeof(NuxPlayerSchedulingInfo)};
    CHECK(nux_player_step_result_scheduling(step_result, &scheduling) ==
          NUX_STATUS_OK);
    CHECK(scheduling.render_revision != 0);
    CHECK(!scheduling.has_wake_deadline);
    CHECK(scheduling.wake_deadline_clock ==
          NUX_MONOTONIC_CLOCK_DOMAIN_UNSPECIFIED);
    CHECK(scheduling.wake_deadline_monotonic_ns == 0);
    CHECK(nux_player_acknowledge_presented(player,
                                           scheduling.render_revision) ==
          NUX_STATUS_OK);
    NuxSemanticSnapshot* semantic_snapshot = NULL;
    CHECK(nux_player_semantic_snapshot(player, &semantic_snapshot) == NUX_STATUS_OK);
    CHECK(semantic_snapshot != NULL);
    NuxSemanticSnapshotInfo semantic_info = {
        .struct_size = sizeof(NuxSemanticSnapshotInfo)};
    CHECK(nux_semantic_snapshot_info(semantic_snapshot, &semantic_info) == NUX_STATUS_OK);
    CHECK(semantic_info.render_revision == scheduling.render_revision);
    CHECK(nux_player_validate_semantic_snapshot(player, semantic_snapshot) == NUX_STATUS_OK);
    NuxSemanticNodeView semantic_node = {.struct_size = sizeof(NuxSemanticNodeView)};
    CHECK(nux_semantic_snapshot_node(semantic_snapshot, semantic_info.node_count,
                                      &semantic_node) == NUX_STATUS_NOT_FOUND);
    NuxScrollRegionView scroll_region = {.struct_size = sizeof(NuxScrollRegionView)};
    CHECK(nux_semantic_snapshot_scroll_region(semantic_snapshot,
                                              semantic_info.scroll_region_count,
                                              &scroll_region) == NUX_STATUS_NOT_FOUND);
    bool semantic_moved = true;
    CHECK(nux_player_reveal_semantic_node(player, semantic_snapshot, UINT32_MAX,
                                          &semantic_moved) == NUX_STATUS_NOT_FOUND);
    CHECK(!semantic_moved);
    semantic_moved = true;
    CHECK(nux_player_scroll_region_by(player, semantic_snapshot,
                                      (uint32_t)semantic_info.scroll_region_count,
                                      0.0f, -10.0f,
                                      &semantic_moved) == NUX_STATUS_NOT_FOUND);
    CHECK(!semantic_moved);
    uint32_t semantic_node_id = UINT32_MAX;
    CHECK(nux_player_semantic_node_for_object(player, semantic_snapshot, NULL,
                                              &semantic_node_id) ==
          NUX_STATUS_NULL_ARGUMENT);
    CHECK(semantic_node_id == 0);
    CHECK(nux_semantic_snapshot_free(semantic_snapshot) == NUX_STATUS_OK);
    NuxIslandFrame island = {.struct_size = sizeof(NuxIslandFrame)};
    size_t island_clips = 7;
    CHECK(nux_player_island_frames(player, step_result, NULL, 0, &island, NULL,
                                   0, &island_clips) == NUX_STATUS_OK);
    CHECK(island_clips == 0);
    CHECK(nux_player_island_frames(player, step_result, NULL, 1, &island, NULL,
                                   0, &island_clips) ==
          NUX_STATUS_NULL_ARGUMENT);
    CHECK(nux_player_island_frames(player, step_result, NULL, 0, &island, NULL,
                                   0, NULL) == NUX_STATUS_NULL_ARGUMENT);
    CHECK(island.struct_size == sizeof(NuxIslandFrame));
    NuxTextFieldLook look = {.struct_size = sizeof(NuxTextFieldLook)};
    CHECK(nux_player_text_fields(player, step_result, NULL, 0, &look) ==
          NUX_STATUS_OK);
    CHECK(nux_player_text_fields(player, step_result, NULL, 1, &look) ==
          NUX_STATUS_NULL_ARGUMENT);
    CHECK(look.struct_size == sizeof(NuxTextFieldLook));
    size_t text_length = 1;
    CHECK(nux_player_scene_text_copy(player, step_result, NULL, NULL, 0,
                                     &text_length) ==
          NUX_STATUS_NULL_ARGUMENT);
    CHECK(text_length == 0);
    CHECK(nux_player_step_result_free(step_result) == NUX_STATUS_OK);

    /* A host driver: asked after the advance, asked again after the round
     * that wrote, released when cleared, replaced, or its player freed. */
    SmokeDriver smoke_driver = {.player = player};
    NuxPlayerDriver driver_table = {
        .struct_size = sizeof(NuxPlayerDriver),
        .context = &smoke_driver,
        .drive = smoke_drive,
        .release = smoke_release_driver,
    };
    NuxPlayerDriver no_drive = driver_table;
    no_drive.drive = NULL;
    CHECK(nux_player_driver_set(player, &no_drive) == NUX_STATUS_NULL_ARGUMENT);
    NuxPlayerDriver short_table = driver_table;
    short_table.struct_size = 4;
    CHECK(nux_player_driver_set(player, &short_table) ==
          NUX_STATUS_INVALID_STRUCT_SIZE);
    CHECK(nux_player_driver_clear(player) == NUX_STATUS_OK);
    CHECK(nux_player_driver_set(player, &driver_table) == NUX_STATUS_OK);
    NuxPlayerStep driven_step = {.struct_size = sizeof(NuxPlayerStep),
                                 .elapsed_seconds = 0.016f};
    CHECK(nux_player_step(player, &driven_step, &step_result) == NUX_STATUS_OK);
    CHECK(smoke_driver.rounds == 2);
    CHECK(smoke_driver.round_zeroes == 1);
    CHECK(nux_player_step_result_scheduling(step_result, &scheduling) ==
          NUX_STATUS_OK);
    CHECK(scheduling.dirty);
    CHECK(scheduling.render_required);
    CHECK(nux_player_step_result_free(step_result) == NUX_STATUS_OK);
    /* The writer ended with its turn. */
    NuxSceneObject artboard_object = {.struct_size = sizeof(NuxSceneObject),
                                      .local_id = 0};
    CHECK(nux_scene_writer_reset(smoke_driver.last_writer, &artboard_object,
                                 NULL) == NUX_STATUS_HANDLE_MISMATCH);
    uint8_t late_batch[64];
    size_t late_length = smoke_width_batch(late_batch);
    NuxSceneCommandOutcome late_outcome = {
        .struct_size = sizeof(NuxSceneCommandOutcome)};
    CHECK(nux_scene_writer_apply_commands(smoke_driver.last_writer,
                                          &artboard_object, late_batch,
                                          late_length, &late_outcome) ==
          NUX_STATUS_HANDLE_MISMATCH);
    CHECK(nux_player_step(player, &driven_step, &step_result) == NUX_STATUS_OK);
    CHECK(smoke_driver.rounds == 3);
    CHECK(nux_player_step_result_free(step_result) == NUX_STATUS_OK);
    CHECK(nux_player_driver_set(player, &driver_table) == NUX_STATUS_OK);
    CHECK(smoke_driver.releases == 1);
    CHECK(nux_player_driver_clear(player) == NUX_STATUS_OK);
    CHECK(smoke_driver.releases == 2);
    CHECK(nux_player_step(player, &driven_step, &step_result) == NUX_STATUS_OK);
    CHECK(smoke_driver.rounds == 3);
    CHECK(nux_player_step_result_free(step_result) == NUX_STATUS_OK);
    CHECK(nux_player_driver_set(player, &driver_table) == NUX_STATUS_OK);

    CHECK(nux_artboard_instance_draw(instance) == NUX_STATUS_OK);
    size_t draw_paths_after_first = counters.draw_paths;
    size_t made_after_first_draw = counters.made;
    size_t released_after_first_draw = counters.released;
    CHECK(draw_paths_after_first > 0);
    CHECK(counters.saves > 0);
    CHECK(counters.saves == counters.restores);
    CHECK(made_after_first_draw > 0);
    CHECK(nux_artboard_instance_draw(instance) == NUX_STATUS_OK);
    CHECK(counters.draw_paths > draw_paths_after_first);
    CHECK(counters.made == made_after_first_draw);
    CHECK(counters.released == released_after_first_draw);
    CHECK(counters.saves == counters.restores);
    /* Deliberately release public parents first. The player retains the native
     * artboard occurrence and renderer binding through its own last release. */
    CHECK(nux_file_free(file) == NUX_STATUS_OK);
    CHECK(nux_artboard_instance_free(instance) == NUX_STATUS_OK);
    CHECK(nux_player_info(player, &player_info) == NUX_STATUS_OK);
    CHECK(counters.made != counters.released);
    CHECK(smoke_driver.releases == 2);
    CHECK(nux_player_free(player) == NUX_STATUS_OK);
    CHECK(smoke_driver.releases == 3);
    CHECK(counters.made == counters.released);

    printf("capi-smoke ok (draw_paths=%zu objects=%zu)\n",
           counters.draw_paths,
           counters.made);
    return 0;
}

/* Exercise the entire real-handle embed loop on the shared native owner. */
typedef struct {
    int argc;
    char **argv;
    int result;
    bool released;
} SmokeJob;

static void run_on_executor(void *context) {
    SmokeJob *job = context;
    job->result = run_smoke(job->argc, job->argv);
}

static void release_executor_job(void *context) {
    ((SmokeJob *)context)->released = true;
}

int main(int argc, char **argv) {
    const NuxExecutor *executor = NULL;
    CHECK(nux_executor_new(&executor) == NUX_STATUS_OK);
    SmokeJob job = {.argc = argc, .argv = argv, .result = 1, .released = false};
    CHECK(nux_executor_submit(executor, &job, run_on_executor,
                              release_executor_job) == NUX_STATUS_OK);
    CHECK(nux_executor_close(executor) == NUX_STATUS_OK);
    bool terminated = false;
    CHECK(nux_executor_wait(executor, UINT64_MAX, &terminated) == NUX_STATUS_OK);
    CHECK(terminated && job.released);
    CHECK(nux_executor_release(executor) == NUX_STATUS_OK);
    return job.result;
}
