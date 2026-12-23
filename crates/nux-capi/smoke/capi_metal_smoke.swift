import Foundation
import Metal
import QuartzCore
import NuxC

final class CompletionBox {
    let semaphore = DispatchSemaphore(value: 0)
}

final class MountBox {
    var bytes: [UInt8]
    var applied = false

    init(bytes: [UInt8]) {
        self.bytes = bytes
    }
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

func appendLE<T: FixedWidthInteger>(_ out: inout [UInt8], _ value: T) {
    var le = value.littleEndian
    withUnsafeBytes(of: &le) { out.append(contentsOf: $0) }
}

func appendCreate(
    _ out: inout [UInt8],
    id: UInt64,
    kind: UInt16,
    parentKind: UInt32,
    parentVal: UInt64
) {
    appendLE(&out, UInt16(NUX_SCENE_COMMAND_TAG_CREATE))
    appendLE(&out, UInt16(0))
    appendLE(&out, UInt32(44))
    appendLE(&out, id)
    appendLE(&out, kind)
    appendLE(&out, UInt16(0))
    appendLE(&out, parentKind)
    appendLE(&out, parentVal)
    appendLE(&out, UInt32(NUX_SCENE_COMMAND_OBJECT_NONE))
    appendLE(&out, UInt64(0))
}

func appendSet4(
    _ out: inout [UInt8],
    targetKind: UInt32,
    targetVal: UInt64,
    property: UInt16,
    valueKind: UInt8,
    bits: UInt32
) {
    appendLE(&out, UInt16(NUX_SCENE_COMMAND_TAG_SET))
    appendLE(&out, UInt16(0))
    appendLE(&out, UInt32(28))
    appendLE(&out, targetKind)
    appendLE(&out, targetVal)
    appendLE(&out, property)
    out.append(valueKind)
    out.append(0)
    appendLE(&out, bits)
}

func solidRectBatch(width: Float, height: Float, argb: UInt32) -> [UInt8] {
    var out: [UInt8] = []
    appendLE(&out, UInt32(NUX_SCENE_COMMAND_BUFFER_MAGIC))
    appendLE(&out, UInt16(NUX_SCENE_COMMAND_BUFFER_REVISION))
    appendLE(&out, UInt16(0))
    appendLE(&out, UInt64(0))
    appendLE(&out, UInt64(NUX_SCENE_COMMAND_SCHEMA_DIGEST))

    appendCreate(
        &out,
        id: 1,
        kind: 409,
        parentKind: UInt32(NUX_SCENE_COMMAND_OBJECT_LOADED),
        parentVal: 0
    )
    appendCreate(
        &out,
        id: 2,
        kind: 3,
        parentKind: UInt32(NUX_SCENE_COMMAND_OBJECT_ID),
        parentVal: 1
    )
    appendSet4(
        &out,
        targetKind: UInt32(NUX_SCENE_COMMAND_OBJECT_ID),
        targetVal: 2,
        property: 13,
        valueKind: UInt8(NUX_SCENE_COMMAND_VALUE_NUMBER),
        bits: (width * 0.5).bitPattern
    )
    appendSet4(
        &out,
        targetKind: UInt32(NUX_SCENE_COMMAND_OBJECT_ID),
        targetVal: 2,
        property: 14,
        valueKind: UInt8(NUX_SCENE_COMMAND_VALUE_NUMBER),
        bits: (height * 0.5).bitPattern
    )
    appendCreate(
        &out,
        id: 3,
        kind: 7,
        parentKind: UInt32(NUX_SCENE_COMMAND_OBJECT_ID),
        parentVal: 2
    )
    appendSet4(
        &out,
        targetKind: UInt32(NUX_SCENE_COMMAND_OBJECT_ID),
        targetVal: 3,
        property: 20,
        valueKind: UInt8(NUX_SCENE_COMMAND_VALUE_NUMBER),
        bits: width.bitPattern
    )
    appendSet4(
        &out,
        targetKind: UInt32(NUX_SCENE_COMMAND_OBJECT_ID),
        targetVal: 3,
        property: 21,
        valueKind: UInt8(NUX_SCENE_COMMAND_VALUE_NUMBER),
        bits: height.bitPattern
    )
    appendCreate(
        &out,
        id: 4,
        kind: 20,
        parentKind: UInt32(NUX_SCENE_COMMAND_OBJECT_ID),
        parentVal: 2
    )
    appendCreate(
        &out,
        id: 5,
        kind: 18,
        parentKind: UInt32(NUX_SCENE_COMMAND_OBJECT_ID),
        parentVal: 4
    )
    appendSet4(
        &out,
        targetKind: UInt32(NUX_SCENE_COMMAND_OBJECT_ID),
        targetVal: 5,
        property: 37,
        valueKind: UInt8(NUX_SCENE_COMMAND_VALUE_COLOR),
        bits: argb
    )

    var total = UInt64(out.count).littleEndian
    withUnsafeBytes(of: &total) { raw in
        for i in 0..<8 {
            out[8 + i] = raw[i]
        }
    }
    return out
}

func mountRectDrive(
    _ context: UnsafeMutableRawPointer?,
    _ round: UnsafePointer<NuxPlayerDriverRound>?,
    _ writer: OpaquePointer?
) -> UInt32 {
    guard let context, let round, let writer else {
        return NUX_STATUS_NULL_ARGUMENT.rawValue
    }
    let box = Unmanaged<MountBox>.fromOpaque(context).takeUnretainedValue()
    if round.pointee.index != 0 || box.applied {
        return NUX_STATUS_OK.rawValue
    }
    box.applied = true
    var root = NuxSceneObject()
    root.struct_size = UInt32(MemoryLayout<NuxSceneObject>.size)
    root.object_kind = UInt32(NUX_SCENE_COMMAND_OBJECT_LOADED)
    root.local_id = 0
    var outcome = NuxSceneCommandOutcome()
    outcome.struct_size = UInt32(MemoryLayout<NuxSceneCommandOutcome>.size)
    let status = box.bytes.withUnsafeBufferPointer { buf in
        nux_scene_writer_apply_commands(writer, &root, buf.baseAddress, buf.count, &outcome)
    }
    check(status == NUX_STATUS_OK.rawValue, "apply solid rect commands")
    check(outcome.refusal == UInt32(NUX_SCENE_COMMAND_REFUSAL_NONE), "command batch accepted")
    check(outcome.created_count == 5, "created five scene objects")
    return NUX_STATUS_OK.rawValue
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

// Mount a solid green rectangle (0xff20_c040 -> BGRA [0x40, 0xc0, 0x20, 0xff])
// distinct from clear_color (0xff11_2233 -> BGRA [0x33, 0x22, 0x11, 0xff]) so
// readback proves scene geometry was actually rasterized by the Metal backend.
let mount = MountBox(bytes: solidRectBatch(width: 4, height: 3, argb: 0xff20_c040))
var driver = NuxPlayerDriver()
driver.struct_size = UInt32(MemoryLayout<NuxPlayerDriver>.size)
driver.context = Unmanaged.passUnretained(mount).toOpaque()
driver.drive = mountRectDrive
check(nux_player_driver_set(player, &driver) == NUX_STATUS_OK.rawValue, "set driver")

var initialStep = NuxPlayerStep()
initialStep.struct_size = UInt32(MemoryLayout<NuxPlayerStep>.size)
var initialResult: OpaquePointer?
check(nux_player_step(player, &initialStep, &initialResult) == NUX_STATUS_OK.rawValue, "initialize player")
check(nux_player_step_result_free(initialResult) == NUX_STATUS_OK.rawValue, "free initial step")
check(nux_player_driver_clear(player) == NUX_STATUS_OK.rawValue, "clear driver")
check(mount.applied, "solid rectangle batch applied")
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
check(outcome.draw_calls > 0, "render submitted draw work for scene geometry")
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
var drawnPixelCount = 0
for y in 0..<drawable.texture.height {
    for x in 0..<drawable.texture.width {
        let offset = y * readbackRowBytes + x * 4
        let b = readbackBytes[offset]
        let g = readbackBytes[offset + 1]
        let r = readbackBytes[offset + 2]
        let a = readbackBytes[offset + 3]
        if b == 0x40 && g == 0xc0 && r == 0x20 && a == 0xff {
            drawnPixelCount += 1
        }
    }
}
check(
    drawnPixelCount > 0,
    "presented drawable contains drawn scene fill distinct from clear color "
        + "(draw_calls=\(outcome.draw_calls), "
        + "logical_flushes=\(outcome.logical_flushes), "
        + "first_bgra=[\(readbackBytes[0]), \(readbackBytes[1]), "
        + "\(readbackBytes[2]), \(readbackBytes[3])])"
)

check(nux_renderer_free(renderer) == NUX_STATUS_OK.rawValue, "free renderer")
check(nux_player_free(player) == NUX_STATUS_OK.rawValue, "free player")
print("swift-metal-smoke ok")
