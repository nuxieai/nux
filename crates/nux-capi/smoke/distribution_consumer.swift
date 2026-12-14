import NuxRuntimeC

@main
enum DistributionConsumer {
    static func main() {
        var file: OpaquePointer?
        var result: OpaquePointer?
        let status = nux_file_import_with_result(nil, 0, nil, &file, &result)
        precondition(status != 0)
        precondition(file == nil)
        if let result {
            var diagnostic = NuxCapiDiagnosticView()
            diagnostic.struct_size = UInt32(MemoryLayout<NuxCapiDiagnosticView>.size)
            _ = nux_capi_result_diagnostic(result, &diagnostic)
            _ = nux_capi_result_free(result)
        }
        var scheduling = NuxPlayerSchedulingInfo()
        scheduling.struct_size = UInt32(MemoryLayout<NuxPlayerSchedulingInfo>.size)
        precondition(
            nux_player_step_result_scheduling(nil, &scheduling) ==
                NUX_STATUS_NULL_ARGUMENT.rawValue
        )
        precondition(
            nux_player_acknowledge_presented(nil, 1) ==
                NUX_STATUS_NULL_ARGUMENT.rawValue
        )
        precondition(nux_capi_abi_version() == NUX_CAPI_ABI_VERSION)
    }
}
