import Foundation
import Metal

do {
    let device = MTLCreateSystemDefaultDevice()!
    precondition(device.name == "Apple M4", "expected Apple M4, got \(device.name)")
    let expectedThreads = Int(CommandLine.arguments[1])!
    let bytes = FileHandle.standardInput.readDataToEndOfFile()
    let library = try device.makeLibrary(data: bytes.withUnsafeBytes { DispatchData(bytes: $0) })
    let function = library.makeFunction(name: "main")!
    let pipeline = try device.makeComputePipelineState(function: function)
    precondition(pipeline.threadExecutionWidth == 32)
    precondition(pipeline.maxTotalThreadsPerThreadgroup >= expectedThreads)
    print("\(device.name): SIMD32 compute pipeline created for \(expectedThreads) threads")
} catch {
    FileHandle.standardError.write(Data("\(error)\n".utf8))
    exit(1)
}
