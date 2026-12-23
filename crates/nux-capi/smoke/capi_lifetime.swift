import Foundation
import NuxC

func check(_ condition: @autoclosure () -> Bool, _ message: String) {
    guard condition() else {
        FileHandle.standardError.write(Data("swift-capi-smoke FAILED: \(message)\n".utf8))
        exit(1)
    }
}

guard CommandLine.arguments.count == 1 else {
    FileHandle.standardError.write(Data("usage: capi_lifetime\n".utf8))
    exit(2)
}

var callbacks = NuxRenderCallbacks()
callbacks.struct_size = UInt32(MemoryLayout<NuxRenderCallbacks>.size)
var file: OpaquePointer?
check(
    nux_file_new_empty(320, 240, &callbacks, &file) == NUX_STATUS_OK.rawValue,
    "new empty file"
)
check(file != nil, "empty file handle")

var artboardCount = 0
check(nux_file_artboard_count(file, &artboardCount) == NUX_STATUS_OK.rawValue, "artboard count")
check(artboardCount == 1, "empty file has one artboard")

var artboard: OpaquePointer?
check(nux_artboard_instance_new(file, 0, &artboard) == NUX_STATUS_OK.rawValue, "artboard")
var player: OpaquePointer?
var playerResult: OpaquePointer?
check(
    nux_player_new_default_with_result(artboard, &player, &playerResult) == NUX_STATUS_OK.rawValue,
    "default player"
)
check(player != nil && playerResult != nil, "player outputs")
check(nux_capi_result_free(playerResult) == NUX_STATUS_OK.rawValue, "free player result")

// Deliberately release the public parents first. The player owns the native
// artboard occurrence and copied metadata, so this order must remain valid.
check(nux_file_free(file) == NUX_STATUS_OK.rawValue, "file-first release")
check(nux_artboard_instance_free(artboard) == NUX_STATUS_OK.rawValue, "artboard-second release")

var info = NuxPlayerInfo()
info.struct_size = UInt32(MemoryLayout<NuxPlayerInfo>.size)
check(nux_player_info(player, &info) == NUX_STATUS_OK.rawValue, "player metadata after parent release")
check(info.kind == NUX_PLAYER_KIND_STATE_MACHINE.rawValue, "default player kind")
let name = UnsafeRawBufferPointer(
    start: info.name.data,
    count: info.name.len
)
check(String(decoding: name, as: UTF8.self) == "main", "owned player name")

var step = NuxPlayerStep()
step.struct_size = UInt32(MemoryLayout<NuxPlayerStep>.size)
step.elapsed_seconds = 0
var stepResult: OpaquePointer?
check(nux_player_step(player, &step, &stepResult) == NUX_STATUS_OK.rawValue,
      "player step")
var scheduling = NuxPlayerSchedulingInfo()
scheduling.struct_size = UInt32(MemoryLayout<NuxPlayerSchedulingInfo>.size)
check(nux_player_step_result_scheduling(stepResult, &scheduling) == NUX_STATUS_OK.rawValue,
      "scheduling snapshot")
check(scheduling.render_revision != 0, "nonzero render revision")
check(!scheduling.has_wake_deadline && scheduling.wake_deadline_monotonic_ns == 0,
      "runtime does not manufacture a wake deadline")
check(scheduling.wake_deadline_clock == NUX_MONOTONIC_CLOCK_DOMAIN_UNSPECIFIED.rawValue,
      "an absent deadline has no clock domain")
check(nux_player_acknowledge_presented(player, scheduling.render_revision) == NUX_STATUS_OK.rawValue,
      "acknowledge exact presented revision")
check(nux_player_step_result_free(stepResult) == NUX_STATUS_OK.rawValue,
      "free scheduling step")
check(nux_player_free(player) == NUX_STATUS_OK.rawValue, "player-last release")

print("swift-capi-lifetime ok")
