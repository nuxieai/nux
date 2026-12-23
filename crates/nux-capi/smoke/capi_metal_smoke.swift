import Foundation
import Metal
import QuartzCore
import NuxC

final class CompletionBox {
    let semaphore = DispatchSemaphore(value: 0)
}

func check(_ condition: @autoclosure () -> Bool, _ message: String) {
    guard condition() else {
        FileHandle.standardError.write(Data("swift-metal-smoke FAILED: \(message)\n".utf8))
        exit(1)
    }
}

func freeResult(_ result: OpaquePointer?, _ expected: UInt32) {
    check(result != nil, "owned result")
    var status = NUX_STATUS_RUNTIME_ERROR.rawValue
    check(nux_capi_result_status(result, &status) == NUX_STATUS_OK.rawValue, "result status")
    check(status == expected, "expected diagnostic status")
    check(nux_capi_result_free(result) == NUX_STATUS_OK.rawValue, "free result")
}

guard CommandLine.arguments.count == 1 else {
    FileHandle.standardError.write(Data("usage: capi_metal_smoke\n".utf8))
    exit(2)
}

var result: OpaquePointer?
var renderer: OpaquePointer?
check(nux_renderer_new_metal(4, 3, &renderer, &result) == NUX_STATUS_OK.rawValue, "renderer")
freeResult(result, NUX_STATUS_OK.rawValue)

var file: OpaquePointer?
result = nil
check(
    nux_file_new_empty_metal(renderer, 4, 3, &file, &result) == NUX_STATUS_OK.rawValue,
    "new empty metal file"
)
freeResult(result, NUX_STATUS_OK.rawValue)

var artboard: OpaquePointer?
check(nux_artboard_instance_new(file, 0, &artboard) == NUX_STATUS_OK.rawValue, "artboard")
var player: OpaquePointer?
check(nux_player_new_static(artboard, &player) == NUX_STATUS_OK.rawValue, "player")

var initialStep = NuxPlayerStep()
initialStep.struct_size = UInt32(MemoryLayout<NuxPlayerStep>.size)
var initialResult: OpaquePointer?
check(nux_player_step(player, &initialStep, &initialResult) == NUX_STATUS_OK.rawValue, "initialize player")
check(nux_player_step_result_free(initialResult) == NUX_STATUS_OK.rawValue, "free initial step")
check(nux_file_free(file) == NUX_STATUS_OK.rawValue, "release file before player")
check(nux_artboard_instance_free(artboard) == NUX_STATUS_OK.rawValue, "release artboard before player")

var rawDevice: UnsafeMutableRawPointer?
result = nil
check(nux_renderer_copy_metal_device(renderer, &rawDevice, &result) == NUX_STATUS_OK.rawValue, "device")
freeResult(result, NUX_STATUS_OK.rawValue)
check(rawDevice != nil, "+1 MTLDevice")
let deviceObject = Unmanaged<AnyObject>.fromOpaque(rawDevice!).takeRetainedValue()
guard let device = deviceObject as? MTLDevice else {
    fatalError("copied pointer is not an MTLDevice")
}

let layer = CAMetalLayer()
layer.device = device
layer.pixelFormat = .bgra8Unorm
layer.framebufferOnly = false
layer.drawableSize = CGSize(width: 4, height: 3)
layer.maximumDrawableCount = 2
layer.allowsNextDrawableTimeout = true
guard let drawable = layer.nextDrawable() else {
    fatalError("configured layer did not vend a drawable")
}

var operation = NuxMetalRenderOperation()
operation.struct_size = UInt32(MemoryLayout<NuxMetalRenderOperation>.size)
operation.drawable_state = UInt32(NUX_METAL_DRAWABLE_STATE_AVAILABLE)
operation.drawable = Unmanaged.passUnretained(drawable).toOpaque()
operation.clear_color = 0xff11_2233
let completion = CompletionBox()
operation.completion_context = Unmanaged.passRetained(completion).toOpaque()
operation.completion_callback = { context in
    guard let context else { return }
    let completion = Unmanaged<CompletionBox>.fromOpaque(context).takeRetainedValue()
    completion.semaphore.signal()
}
var outcome = NuxRendererOutcome()
outcome.struct_size = UInt32(MemoryLayout<NuxRendererOutcome>.size)
result = OpaquePointer(bitPattern: 1)
check(
    nux_renderer_render_player(renderer, player, &operation, &outcome, &result) == NUX_STATUS_OK.rawValue,
    "render"
)
check(result == nil, "success render performs no diagnostic allocation")
check(outcome.disposition == UInt32(NUX_RENDERER_DISPOSITION_PRESENTED), "presented")
check(
    completion.semaphore.wait(timeout: .now() + 5) == .success,
    "deferred Metal completion"
)

let readbackRowBytes = 256
let readbackLength = readbackRowBytes * drawable.texture.height
guard let readbackBuffer = device.makeBuffer(
          length: readbackLength,
          options: .storageModeShared
      ),
      let readbackQueue = device.makeCommandQueue(),
      let readbackCommand = readbackQueue.makeCommandBuffer(),
      let readbackEncoder = readbackCommand.makeBlitCommandEncoder() else {
    fatalError("could not construct Metal drawable readback")
}
readbackEncoder.copy(
    from: drawable.texture,
    sourceSlice: 0,
    sourceLevel: 0,
    sourceOrigin: MTLOrigin(x: 0, y: 0, z: 0),
    sourceSize: MTLSize(
        width: drawable.texture.width,
        height: drawable.texture.height,
        depth: 1
    ),
    to: readbackBuffer,
    destinationOffset: 0,
    destinationBytesPerRow: readbackRowBytes,
    destinationBytesPerImage: readbackLength
)
readbackEncoder.endEncoding()
readbackCommand.commit()
readbackCommand.waitUntilCompleted()
check(readbackCommand.status == .completed, "drawable readback completed")
let readbackBytes = readbackBuffer.contents().assumingMemoryBound(to: UInt8.self)
var hasNonblackPixel = false
for y in 0..<drawable.texture.height {
    for x in 0..<drawable.texture.width {
        let offset = y * readbackRowBytes + x * 4
        if readbackBytes[offset] != 0 ||
            readbackBytes[offset + 1] != 0 ||
            readbackBytes[offset + 2] != 0 {
            hasNonblackPixel = true
        }
    }
}
check(
    hasNonblackPixel,
    "presented drawable contains nonblack pixels "
        + "(draw_calls=\(outcome.draw_calls), "
        + "logical_flushes=\(outcome.logical_flushes), "
        + "first_bgra=[\(readbackBytes[0]), \(readbackBytes[1]), "
        + "\(readbackBytes[2]), \(readbackBytes[3])])"
)

check(nux_renderer_free(renderer) == NUX_STATUS_OK.rawValue, "free renderer")
check(nux_player_free(player) == NUX_STATUS_OK.rawValue, "free player")
print("swift-metal-smoke ok")
