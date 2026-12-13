import Foundation
import CoreGraphics
import ImageIO
import Metal
import QuartzCore
import NuxieRuntimeC

final class CompletionBox {
    let semaphore = DispatchSemaphore(value: 0)
}

final class DecodeBox {
    var pixels: UnsafeMutableRawPointer?
    var pixelCount = 0
    var calls = 0
    var retains = 0
    var releases = 0
    var nestedABI = UInt32(NUX_CAPI_ABI_VERSION)

    deinit { free(pixels) }
}

func retainPixels(_ context: UnsafeMutableRawPointer?) {
    guard let context else { return }
    let box = Unmanaged<DecodeBox>.fromOpaque(context).takeUnretainedValue()
    box.retains += 1
    box.nestedABI = nux_capi_abi_version()
}

func releasePixels(_ context: UnsafeMutableRawPointer?) {
    guard let context else { return }
    Unmanaged<DecodeBox>.fromOpaque(context).takeUnretainedValue().releases += 1
}

func decodeImage(
    _ context: UnsafeMutableRawPointer?,
    _ request: UnsafePointer<NuxImageDecodeRequest>?,
    _ outImage: UnsafeMutablePointer<NuxDecodedImage>?
) -> UInt32 {
    guard let context, let request, let outImage,
          let encodedPointer = request.pointee.encoded.data else {
        return UInt32(NUX_ASSET_CALLBACK_STATUS_FAILED)
    }
    let box = Unmanaged<DecodeBox>.fromOpaque(context).takeUnretainedValue()
    let encoded = Data(bytes: encodedPointer, count: request.pointee.encoded.len)
    guard let source = CGImageSourceCreateWithData(encoded as CFData, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
        return UInt32(NUX_ASSET_CALLBACK_STATUS_FAILED)
    }
    let width = image.width
    let height = image.height
    let rowBytes = width * 4
    let count = rowBytes * height
    guard width > 0, height > 0,
          width <= Int(request.pointee.maximum_dimension),
          height <= Int(request.pointee.maximum_dimension),
          count <= request.pointee.maximum_decoded_bytes else {
        return UInt32(NUX_ASSET_CALLBACK_STATUS_FAILED)
    }
    free(box.pixels)
    box.pixels = calloc(1, count)
    box.pixelCount = count
    guard let pixels = box.pixels,
          let colors = CGColorSpace(name: CGColorSpace.sRGB),
          let bitmap = CGContext(
            data: pixels, width: width, height: height, bitsPerComponent: 8,
            bytesPerRow: rowBytes, space: colors,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue |
                CGBitmapInfo.byteOrder32Big.rawValue
          ) else {
        return UInt32(NUX_ASSET_CALLBACK_STATUS_FAILED)
    }
    bitmap.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    box.calls += 1
    var retained = NuxRetainedBytes()
    retained.struct_size = UInt32(MemoryLayout<NuxRetainedBytes>.size)
    retained.data = UnsafePointer(pixels.assumingMemoryBound(to: UInt8.self))
    retained.len = count
    retained.owner = context
    retained.retain = retainPixels
    retained.release = releasePixels
    var decoded = NuxDecodedImage()
    decoded.struct_size = UInt32(MemoryLayout<NuxDecodedImage>.size)
    decoded.width = UInt32(width)
    decoded.height = UInt32(height)
    decoded.row_bytes = UInt32(rowBytes)
    decoded.pixel_format = UInt32(NUX_PIXEL_FORMAT_RGBA8_PREMULTIPLIED_SRGB)
    decoded.pixels = retained
    outImage.pointee = decoded
    return UInt32(NUX_ASSET_CALLBACK_STATUS_OK)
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

func stringView(_ pointer: UnsafePointer<CChar>, count: Int) -> NuxStringView {
    var view = NuxStringView()
    view.data = pointer
    view.len = count
    return view
}

func importConfigured(
    renderer: OpaquePointer?,
    bytes: Data,
    hooks: inout NuxAssetHooks,
    composed: Bool,
    file: inout OpaquePointer?,
    result: inout OpaquePointer?
) -> UInt32 {
    func call(
        _ config: inout NuxFileImportConfig
    ) -> UInt32 {
        bytes.withUnsafeBytes { rawBytes in
            nux_file_import_metal(
                renderer,
                rawBytes.bindMemory(to: UInt8.self).baseAddress,
                rawBytes.count,
                &config,
                &file,
                &result
            )
        }
    }

    guard composed else {
        return withUnsafePointer(to: &hooks) { hooksPointer in
            var config = NuxFileImportConfig()
            config.struct_size = UInt32(MemoryLayout<NuxFileImportConfig>.size)
            config.asset_hooks = hooksPointer
            return call(&config)
        }
    }
    return "bridge".withCString { moduleName in
        "GenericHostChanges".withCString { scriptName in
            "lua".withCString { luaExtension in
                "pixel.png".withCString { imageName in
                    "png".withCString { pngExtension in
                        var host = NuxHostCommandImportConfig()
                        host.struct_size = UInt32(
                            MemoryLayout<NuxHostCommandImportConfig>.size
                        )
                        host.module_name = stringView(moduleName, count: 6)
                        host.max_script_memory_bytes = 64 * 1024 * 1024
                        host.max_script_interrupts_per_callback = 50_000
                        host.max_commands_per_step = 256
                        host.max_value_depth = 32
                        host.max_value_nodes = 4_096
                        host.max_identifier_bytes = 4_096
                        host.max_string_bytes = 1024 * 1024
                        host.max_value_bytes = 4 * 1024 * 1024
                        host.max_command_bytes_per_step = 4 * 1024 * 1024

                        var script = NuxExpectedFileAssetDescriptor()
                        script.struct_size = UInt32(
                            MemoryLayout<NuxExpectedFileAssetDescriptor>.size
                        )
                        script.ordinal = 0
                        script.kind = NUX_FILE_ASSET_KIND_SCRIPT.rawValue
                        script.has_authored_id = 1
                        script.authored_id = 0
                        script.name = stringView(scriptName, count: 18)
                        script.file_extension = stringView(luaExtension, count: 3)
                        script.is_embedded = 1
                        script.has_contents_record = 1

                        var image = NuxExpectedFileAssetDescriptor()
                        image.struct_size = UInt32(
                            MemoryLayout<NuxExpectedFileAssetDescriptor>.size
                        )
                        image.ordinal = 1
                        image.kind = NUX_FILE_ASSET_KIND_IMAGE.rawValue
                        image.has_authored_id = 1
                        image.authored_id = 7
                        image.name = stringView(imageName, count: 9)
                        image.file_extension = stringView(pngExtension, count: 3)
                        image.is_embedded = 1
                        image.has_contents_record = 1
                        image.required_provider_flags = UInt32(
                            NUX_FILE_ASSET_PROVIDER_IMAGE_DECODE
                        )
                        let expected = [script, image]
                        return expected.withUnsafeBufferPointer { expectedBuffer in
                            withUnsafePointer(to: &host) { hostPointer in
                                withUnsafePointer(to: &hooks) { hooksPointer in
                                    var config = NuxFileImportConfig()
                                    config.struct_size = UInt32(
                                        MemoryLayout<NuxFileImportConfig>.size
                                    )
                                    config.host_commands = hostPointer
                                    config.asset_hooks = hooksPointer
                                    config.expected_assets = expectedBuffer.baseAddress
                                    config.expected_asset_count = expectedBuffer.count
                                    return call(&config)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

guard CommandLine.arguments.count == 2 ||
        (CommandLine.arguments.count == 3 && CommandLine.arguments[2] == "--composed") else {
    FileHandle.standardError.write(Data("usage: capi_metal_smoke <file.riv> [--composed]\n".utf8))
    exit(2)
}

let composed = CommandLine.arguments.count == 3

let bytes = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]))
var file: OpaquePointer?
let decoder = DecodeBox()
var hooks = NuxAssetHooks()
hooks.struct_size = UInt32(MemoryLayout<NuxAssetHooks>.size)
hooks.context = Unmanaged.passUnretained(decoder).toOpaque()
hooks.decode_image = decodeImage
hooks.maximum_external_asset_bytes = 64 * 1024 * 1024
hooks.maximum_total_external_asset_bytes = 256 * 1024 * 1024
hooks.maximum_image_dimension = 8192
hooks.maximum_decoded_image_bytes = 256 * 1024 * 1024
hooks.maximum_total_decoded_image_bytes = 512 * 1024 * 1024
var result: OpaquePointer?
var renderer: OpaquePointer?
check(nux_renderer_new_metal(4, 3, &renderer, &result) == NUX_STATUS_OK.rawValue, "renderer")
freeResult(result, NUX_STATUS_OK.rawValue)
result = nil
check(
    importConfigured(
        renderer: renderer,
        bytes: bytes,
        hooks: &hooks,
        composed: composed,
        file: &file,
        result: &result
    ) == NUX_STATUS_OK.rawValue,
    "import"
)
freeResult(result, NUX_STATUS_OK.rawValue)
check(decoder.calls == 1, "one image decode")
check(decoder.retains == 1 && decoder.releases == 1, "balanced decoded pixels")
check(decoder.nestedABI == 0, "callback reentry rejected")
var assetCount = 0
check(nux_file_asset_count(file, &assetCount) == NUX_STATUS_OK.rawValue, "asset count")
check(assetCount == (composed ? 2 : 1), "file asset catalog")
var asset = NuxFileAssetDescriptorView()
asset.struct_size = UInt32(MemoryLayout<NuxFileAssetDescriptorView>.size)
check(nux_file_asset_descriptor(file, 0, &asset) == NUX_STATUS_OK.rawValue, "asset descriptor")
check(
    asset.kind == (composed ? NUX_FILE_ASSET_KIND_SCRIPT.rawValue :
                              NUX_FILE_ASSET_KIND_IMAGE.rawValue),
    "first catalog kind"
)
if composed {
    check(asset.required_provider_flags == 0, "script provider requirements")
    asset.struct_size = UInt32(MemoryLayout<NuxFileAssetDescriptorView>.size)
    check(nux_file_asset_descriptor(file, 1, &asset) == NUX_STATUS_OK.rawValue, "image descriptor")
    check(asset.kind == NUX_FILE_ASSET_KIND_IMAGE.rawValue, "image catalog kind")
}
check(
    asset.required_provider_flags == UInt32(NUX_FILE_ASSET_PROVIDER_IMAGE_DECODE),
    "image decode provider requirement"
)
var artboard: OpaquePointer?
check(nux_artboard_instance_new(file, 0, &artboard) == NUX_STATUS_OK.rawValue, "artboard")
var viewModel: OpaquePointer?
if composed {
    // Legacy .riv authored view-model instancing was retired with mechanical_port;
    // verify the ABI entrypoint fails closed with NUX_STATUS_NOT_FOUND.
    check(
        nux_view_model_instance_new_authored(file, 0, 0, &viewModel) == NUX_STATUS_NOT_FOUND.rawValue,
        "retired authored view model returns not found"
    )
    check(viewModel == nil, "retired authored view model writes null handle")
}
var player: OpaquePointer?
if composed {
    check(
        "HostCommands".withCString { name in
            let view = stringView(name, count: 12)
            return nux_player_new_state_machine_named(artboard, view, &player)
        } == NUX_STATUS_OK.rawValue,
        "state-machine player"
    )
} else {
    check(nux_player_new_static(artboard, &player) == NUX_STATUS_OK.rawValue, "player")
}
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

if composed {
    var stepResult: OpaquePointer?
    var down = NuxPlayerPointerEvent()
    down.kind = NUX_PLAYER_POINTER_KIND_DOWN.rawValue
    down.x = 50
    down.y = 50
    var up = NuxPlayerPointerEvent()
    up.kind = NUX_PLAYER_POINTER_KIND_UP.rawValue
    up.x = 50
    up.y = 50
    let pointers = [down, up]
    let stepStatus = pointers.withUnsafeBufferPointer { pointerBuffer in
        var step = NuxPlayerStep()
        step.struct_size = UInt32(MemoryLayout<NuxPlayerStep>.size)
        step.pointers = pointerBuffer.baseAddress
        step.pointer_count = pointerBuffer.count
        step.elapsed_seconds = 0.016
        step.correlation_id = 44
        return nux_player_step(player, &step, &stepResult)
    }
    check(stepStatus == NUX_STATUS_OK.rawValue, "state-machine player step")
    var stepInfo = NuxPlayerStepInfo()
    stepInfo.struct_size = UInt32(MemoryLayout<NuxPlayerStepInfo>.size)
    check(
        nux_player_step_result_info(stepResult, &stepInfo) == NUX_STATUS_OK.rawValue,
        "step info"
    )
    check(nux_player_step_result_free(stepResult) == NUX_STATUS_OK.rawValue, "free player step")
}

check(nux_renderer_free(renderer) == NUX_STATUS_OK.rawValue, "free renderer")
check(nux_player_free(player) == NUX_STATUS_OK.rawValue, "free player")
check(nux_view_model_instance_free(viewModel) == NUX_STATUS_OK.rawValue, "free view model")
check(decoder.calls == 1, "render does not call host decoder again")
print("swift-metal-smoke ok")
