import Foundation
import Metal

let source = URL(fileURLWithPath: CommandLine.arguments[1])
let device = MTLCreateSystemDefaultDevice()!
let queue = device.makeCommandQueue()!
let library = try device.makeLibrary(source: String(contentsOf: source, encoding: .utf8), options: nil)
let pipeline = try device.makeComputePipelineState(function: library.makeFunction(name: "wave64_uniform")!)
precondition(pipeline.threadExecutionWidth == 32)

let sentinel = SIMD4<UInt32>(repeating: 0xdeadbeef)

func run(_ physical: Int, _ logical: SIMD3<UInt32>, _ group: SIMD3<UInt32>) -> (rows: [SIMD4<UInt32>], reads: [UInt32]) {
    let buffer = device.makeBuffer(length: physical * 16, options: .storageModeShared)!
    let output = buffer.contents().bindMemory(to: SIMD4<UInt32>.self, capacity: physical)
    output.initialize(repeating: sentinel, count: physical)
    let reads = device.makeBuffer(length: physical * 16, options: .storageModeShared)!
    let first = reads.contents().bindMemory(to: UInt32.self, capacity: physical * 4)
    first.initialize(repeating: sentinel.x, count: physical * 4)
    let commands = queue.makeCommandBuffer()!
    let encoder = commands.makeComputeCommandEncoder()!
    encoder.setComputePipelineState(pipeline)
    encoder.setBuffer(buffer, offset: 0, index: 0)
    encoder.setBuffer(reads, offset: 0, index: 3)
    var logical = logical
    var group = group
    encoder.setBytes(&logical, length: MemoryLayout<SIMD3<UInt32>>.stride, index: 1)
    encoder.setBytes(&group, length: MemoryLayout<SIMD3<UInt32>>.stride, index: 2)
    encoder.dispatchThreadgroups(MTLSize(width: Int(group.x) + 1,
                                         height: Int(group.y) + 1,
                                         depth: Int(group.z) + 1),
                                 threadsPerThreadgroup: MTLSize(width: physical, height: 1, depth: 1))
    encoder.endEncoding()
    commands.commit()
    commands.waitUntilCompleted()
    precondition(commands.status == .completed, String(describing: commands.error))
    return (Array(UnsafeBufferPointer(start: output, count: physical)),
            Array(UnsafeBufferPointer(start: first, count: physical * 4)))
}

for physical in [128, 1024] {
    let (rows, reads) = run(physical, SIMD3(UInt32(physical), 1, 1), .zero)
    for tid in 0..<physical {
        let wave = tid / 64
        let lane = tid % 64
        let active = wave == 0 ? lane < 16 : (40..<48).contains(lane)
        let expected = SIMD4<UInt32>(wave == 0 ? 1 : 2, wave == 0 ? 1 : 4,
                                     active && wave != 0 ? UInt32(wave * 64 + 40) : 0,
                                     active ? 1 : 0)
        precondition(rows[tid] == expected, "lane \(tid): \(rows[tid]) != \(expected)")
        for iteration in 0..<4 {
            let ran = active && (wave != 0 || iteration == 0)
            precondition(reads[tid * 4 + iteration] == (ran ? expected.z : sentinel.x),
                         "unexpected first lane at thread \(tid), iteration \(iteration)")
        }
    }
}

let (padded, paddedReads) = run(64, SIMD3(8, 6, 1), SIMD3(3, 5, 1))
for tid in 0..<48 {
    precondition(padded[tid] == SIMD4(UInt32(24 + tid % 8), UInt32(30 + tid / 8), 1, 1))
}
precondition(padded[48...].allSatisfy { $0 == sentinel })
precondition(paddedReads[(48 * 4)...].allSatisfy { $0 == sentinel.x })
print("Wave64 fixtures passed: 48/64, 128, 1024 threads on \(device.name)")
