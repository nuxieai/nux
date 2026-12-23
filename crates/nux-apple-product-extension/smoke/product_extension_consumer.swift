import NuxC
import NuxMachineC

@main
enum ProductExtensionConsumer {
    static func main() {
        let name = NuxStringView(data: nil, len: 0)
        let registerStatus = nux_product_file_register_shader(nil, name, nil, 0)
        precondition(registerStatus != NUX_STATUS_OK.rawValue)
        precondition(nux_machine_session_free(nil) == NUX_MACHINE_OK)
    }
}
