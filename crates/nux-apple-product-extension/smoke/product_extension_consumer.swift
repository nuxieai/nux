import NuxC
import NuxMachineC

@main
enum ProductExtensionConsumer {
    static func main() {
        var file: OpaquePointer?
        var result: OpaquePointer?
        let status = nux_product_file_import_configured(
            nil,
            nil,
            0,
            nil,
            &file,
            &result
        )
        precondition(status != NUX_STATUS_OK.rawValue)
        precondition(file == nil)
        if let result {
            _ = nux_capi_result_free(result)
        }
        let name = NuxStringView(data: nil, len: 0)
        let registerStatus = nux_product_file_register_shader(nil, name, nil, 0)
        precondition(registerStatus != NUX_STATUS_OK.rawValue)
        precondition(nux_machine_session_free(nil) == NUX_MACHINE_OK)
    }
}
