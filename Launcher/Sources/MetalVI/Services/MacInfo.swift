import Foundation
import Darwin

/// The chip and the memory of this Mac, read at run time with sysctl.
enum MacInfo {
    /// `machdep.cpu.brand_string`, for example "Apple M4".
    static let chipName: String = {
        var size = 0
        guard sysctlbyname("machdep.cpu.brand_string", nil, &size, nil, 0) == 0, size > 1 else {
            return "Apple Silicon"
        }
        var buffer = [CChar](repeating: 0, count: size)
        guard sysctlbyname("machdep.cpu.brand_string", &buffer, &size, nil, 0) == 0 else {
            return "Apple Silicon"
        }
        let name = String(cString: buffer).trimmingCharacters(in: .whitespaces)
        return name.isEmpty ? "Apple Silicon" : name
    }()

    /// `hw.memsize` in bytes (0 if it could not be read).
    static let memoryBytes: UInt64 = {
        var value: UInt64 = 0
        var size = MemoryLayout<UInt64>.size
        guard sysctlbyname("hw.memsize", &value, &size, nil, 0) == 0 else { return 0 }
        return value
    }()

    /// The unified memory in whole gigabytes (GiB, as macOS shows it).
    static var memoryGB: Int {
        Int((Double(memoryBytes) / 1_073_741_824).rounded())
    }

    /// A Mac with 16 GB or less (and one whose memory could not be read). The launcher's
    /// texture and pinning defaults are smaller there: a cutscene run at the larger ones
    /// reached a footprint of 11 to 13 GiB of 16.
    static var hasSixteenGBOrLess: Bool {
        memoryGB <= 16
    }
}

/// Defaults that depend on this Mac's memory.
enum MemoryDefaults {
    /// The texture resolution cap (`XH_GPU_TEXTURE_MAX`). The title's census at frame
    /// 3,456 of a cutscene estimated 4,226 MB of textures at 2048 and 1,432 MB at 512.
    /// 512 on 16 GB Macs, with an 1,800 MB pool: a SARC0015 run at 256 and 1,200 MB
    /// showed surfaces without their textures.
    static var textureMax: String { MacInfo.hasSixteenGBOrLess ? "512" : "2048" }
    /// The texture pool budget in MB (`XH_GPU_HEAP_TEXTURE_MB`).
    static var heapTextureMB: String { MacInfo.hasSixteenGBOrLess ? "1800" : "2400" }
    /// The most touched game memory wired in MB (`XH_MEM_PIN_MAX_MB`).
    static var pinMaxMB: String { MacInfo.hasSixteenGBOrLess ? "6500" : "7500" }
    /// The game's picture (`XH_TITLE_OUTPUT`): 1280x720 on 16 GB Macs, so the title's
    /// output-sized targets are 1280x720 instead of 1080 lines; the screen's shape elsewhere.
    static var titleOutput: String { MacInfo.hasSixteenGBOrLess ? "1280x720" : DisplayInfo.screenValue }
    /// The render scale (`XH_TITLE_RENDER_SCALE`): with 1280x720, the game's own 2/3 renders
    /// 853x480 inside, the size 0.4448 of 1920x1080 rendered before.
    static var renderScale: String { MacInfo.hasSixteenGBOrLess ? "0.6667" : "0.4448" }
    /// Frame generation (`XH_GPU_FRAMEGEN`): off on 16 GB Macs, where the GPU is the limit
    /// and the interpolated frames cost GPU time and memory; MetalFX 2x elsewhere.
    /// The console profile (`XH_CONSOLE_MODE`): Series S (0x60).
    static let consoleMode = "0x60"
    static var frameGen: String { MacInfo.hasSixteenGBOrLess ? "off" : "metalfx" }
}
