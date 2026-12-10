import Foundation

struct BundledRuntimeInfo {
    let runtimeDir: URL?
    let xhostPath: String?
    let metalIRConverterPath: String?
    let nativeMetallibDirectDir: String?
    let nativeMetallibMirrorDir: String?
    let nativeMetallibCount: Int
    let seedStateDir: String?
    let buildStamp: String?

    var isFullyBundled: Bool {
        xhostPath != nil && metalIRConverterPath != nil
    }
}

enum BundledRuntime {
    static let systemMetalConverterPaths = [
        "/usr/local/lib/libmetalirconverter.dylib",
        "/opt/homebrew/lib/libmetalirconverter.dylib"
    ]

    static func inspect() -> BundledRuntimeInfo {
        let fm = FileManager.default
        guard let resURL = Bundle.main.resourceURL else {
            return BundledRuntimeInfo(
                runtimeDir: nil,
                xhostPath: nil,
                metalIRConverterPath: nil,
                nativeMetallibDirectDir: nil,
                nativeMetallibMirrorDir: nil,
                nativeMetallibCount: 0,
                seedStateDir: nil,
                buildStamp: nil
            )
        }
        let runtime = resURL.appendingPathComponent("Runtime", isDirectory: true)
        guard fm.fileExists(atPath: runtime.path) else {
            return BundledRuntimeInfo(
                runtimeDir: nil,
                xhostPath: nil,
                metalIRConverterPath: nil,
                nativeMetallibDirectDir: nil,
                nativeMetallibMirrorDir: nil,
                nativeMetallibCount: 0,
                seedStateDir: nil,
                buildStamp: nil
            )
        }

        let xhost = runtime.appendingPathComponent("xhost").path
        let dylib = runtime.appendingPathComponent("libmetalirconverter.dylib").path
        let metallibDirect = runtime.appendingPathComponent("native-metallib-81-direct").path
        let metallib81 = runtime.appendingPathComponent("native-metallib-81").path
        let metallibPlay = runtime.appendingPathComponent("native-metallib-play").path
        let directDir = fm.fileExists(atPath: metallibDirect) ? metallibDirect : nil
        let mirrorDir = fm.fileExists(atPath: metallib81)
            ? metallib81
            : (fm.fileExists(atPath: metallibPlay) ? metallibPlay : nil)
        let seedState = runtime.appendingPathComponent("state_after_y2").path
        let stampURL = runtime.appendingPathComponent("build_info.txt")

        let stamp = (try? String(contentsOf: stampURL, encoding: .utf8))?
            .trimmingCharacters(in: .whitespacesAndNewlines)

        let countSource = directDir ?? mirrorDir
        let metallibCount = countSource.map { Self.countMetallibs(in: $0) } ?? 0

        return BundledRuntimeInfo(
            runtimeDir: runtime,
            xhostPath: fm.isExecutableFile(atPath: xhost) ? xhost : nil,
            metalIRConverterPath: fm.fileExists(atPath: dylib) ? dylib : nil,
            nativeMetallibDirectDir: directDir,
            nativeMetallibMirrorDir: mirrorDir,
            nativeMetallibCount: metallibCount,
            seedStateDir: fm.fileExists(atPath: seedState) ? seedState : nil,
            buildStamp: stamp
        )
    }

    static func countMetallibs(in path: String) -> Int {
        let entries = (try? FileManager.default.contentsOfDirectory(atPath: path)) ?? []
        return entries.filter { $0.hasSuffix(".metallib") }.count
    }

    /// Resolves the best available libmetalirconverter.dylib: prefers the bundled copy
    /// so the app works identically on clean Macs without Apple's Metal Shader Converter installed.
    static func resolvedMetalConverterPath() -> String? {
        let bundled = inspect()
        if let path = bundled.metalIRConverterPath {
            return path
        }
        let fm = FileManager.default
        for p in systemMetalConverterPaths where fm.fileExists(atPath: p) {
            return p
        }
        return nil
    }

    /// Apple's `metal` compiler, which the game uses to build its shaders ahead of time
    /// (`XH_METAL_COMPILER`; without it every shader is compiled on the device while the
    /// game runs, at seconds a frame until its cache has filled). Found when the game is
    /// launched: what `xcrun` gives as it is, else through an Xcode in /Applications or one
    /// Spotlight knows, wherever it is installed. The bundle holds no path of the machine
    /// it was built on, so the game's own built-in places to look are not relied on.
    static func resolvedMetalCompilerPath() -> String? {
        if let known = metalCompiler { return known.isEmpty ? nil : known }
        func output(_ tool: String, _ arguments: [String], developer: String? = nil) -> String? {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: tool)
            process.arguments = arguments
            var environment = ProcessInfo.processInfo.environment
            if let developer { environment["DEVELOPER_DIR"] = developer }
            process.environment = environment
            let pipe = Pipe()
            process.standardOutput = pipe
            process.standardError = FileHandle.nullDevice
            guard (try? process.run()) != nil else { return nil }
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            guard process.terminationStatus == 0 else { return nil }
            return String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        let fm = FileManager.default
        func metal(developer: String?) -> String? {
            guard let path = output("/usr/bin/xcrun", ["-sdk", "macosx", "-f", "metal"], developer: developer),
                  fm.isExecutableFile(atPath: path) else { return nil }
            return path
        }
        var found = metal(developer: nil)
        if found == nil {
            var developers = ["/Applications/Xcode.app/Contents/Developer"]
            let xcodes = output("/usr/bin/mdfind", ["kMDItemCFBundleIdentifier == 'com.apple.dt.Xcode'"]) ?? ""
            for app in xcodes.split(separator: "\n") {
                developers.append(String(app) + "/Contents/Developer")
            }
            for developer in developers where found == nil && fm.fileExists(atPath: developer) {
                found = metal(developer: developer)
            }
        }
        metalCompiler = found ?? ""
        return found
    }
    private static var metalCompiler: String?
}
