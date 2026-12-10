import Foundation
import AppKit

struct LaunchPlan {
    let binaryPath: String
    let exePath: String
    let workingDirectory: String
    let environment: [String: String]
    let logPath: String
    let runName: String
    let runDirectory: String?
    let screenshotDir: String?
    let cliPreview: String
}

enum LaunchError: LocalizedError {
    case invalidDumpFolder
    case missingExecutable(String)
    case missingBinary(String)
    case failedToSpawn(String)
    case renderSizeTooLarge(String)

    var errorDescription: String? {
        switch self {
        case .invalidDumpFolder:
            return "Please select and verify your game dump folder first."
        case .missingExecutable(let path):
            return "Could not find game_scarlett_master.exe at \(path)."
        case .missingBinary(let path):
            return "Could not find an executable xhost binary at \(path)."
        case .failedToSpawn(let msg):
            return "Failed to launch the game: \(msg)"
        case .renderSizeTooLarge(let msg):
            return msg
        }
    }
}

enum GameLauncherService {
    /// The largest size the game has rendered at inside without running out of its own
    /// memory: 1344x756. Larger sizes end in the title's allocation-failure trap at
    /// game_scarlett_master.exe+0x2219651 while it starts, in both console modes:
    /// Series S (0x60) at 1440x810 (play_presets.sh pr_9) and 1920x1080 (pr_8, three launcher runs of 2026-12-08 and one
    /// timed run of 2026-12-09), Series X (0x64) at 1440x810 and 1920x1080 (one run each, 2026-12-09).
    /// 1344x756 ran in both modes (pr_10; one Series X run of 30 s).
    static let largestRun = (width: 1344, height: 756)

    /// Why the settings would make the game render too large (nil: they do not).
    static func renderSizeProblem(envValues: [String: String]) -> String? {
        func value(_ key: String) -> String {
            (envValues[key] ?? EnvCatalog.byKey[key]?.recommendedValue ?? "").trimmingCharacters(in: .whitespaces)
        }
        let output = DisplayInfo.outputSize(value("XH_TITLE_OUTPUT"))
        let scale: Double
        if DisplayInfo.isNative(value("XH_GPU_UPSCALER")) {
            scale = 1.0 // no upscaler: the game renders at the output size (buildPlan)
        } else if let parsed = Double(value("XH_TITLE_RENDER_SCALE")) {
            scale = parsed
        } else {
            return nil
        }
        let size = DisplayInfo.renderSize(output: output, scale: scale)
        let limit = largestRun
        guard size.width * size.height > limit.width * limit.height else { return nil }
        return "The game would render at \(size.width)x\(size.height) inside, larger than the \(limit.width)x\(limit.height) that has run; larger sizes run out of the game's memory while it starts. Choose one of the three modes."
    }

    /// The upscaler to run in place of the game's own FidelityFX upscaler where it cannot run
    /// (an output other than 1920x1080), for the environment `env` the game is started with;
    /// nil where nothing is replaced. Mirrors `xenora_host::patch::upscaler_fallback`.
    static func upscalerFallback(env: [String: String]) -> String? {
        let asked = (env["XH_GPU_UPSCALER"] ?? "").trimmingCharacters(in: .whitespaces).lowercased()
        let framegen = ["metalfx", "1", "on"].contains((env["XH_GPU_FRAMEGEN"] ?? "").trimmingCharacters(in: .whitespaces).lowercased())
        let titleChain: Bool
        switch asked {
        case "metalfx", "native": titleChain = false
        case "": titleChain = !framegen
        default: titleChain = true
        }
        let output = DisplayInfo.outputSize((env["XH_TITLE_OUTPUT"] ?? "").trimmingCharacters(in: .whitespaces))
        guard titleChain, output != DisplayInfo.defaultOutput else { return nil }
        return output.width * output.height <= largestRun.width * largestRun.height ? "native" : "metalfx"
    }

    static func generateRunName(config: LauncherConfig) -> String {
        let df = DateFormatter()
        df.dateFormat = "yyyy-MM-dd_HH-mm"
        let stamp = df.string(from: Date())
        let mode = config.renderMode.shortLabel.lowercased()
        let rawTex = config.envValues["XH_GPU_TEXTURE_MAX"] ?? MemoryDefaults.textureMax
        let tex = rawTex.isEmpty ? "full" : "\(rawTex)x"
        let rtValue = config.envValues["XH_GPU_RT"] ?? "metal"
        let rtTag = rtValue == "metal" ? "rt" : (rtValue == "shadows" ? "rtshadow" : "nort")

        let adjectives = ["neon", "vice", "solar", "prism", "cobalt", "crimson", "velvet", "apex", "hyper", "nova", "lunar", "cyber"]
        let nouns = ["viper", "palm", "mirage", "drifter", "horizon", "falcon", "pulse", "comet", "tiger", "spark", "crest", "wave"]
        let adj = adjectives.randomElement() ?? "vice"
        let noun = nouns.randomElement() ?? "run"

        return "\(stamp)_\(mode)-\(rtTag)-\(tex)_\(adj)-\(noun)"
    }

    /// The runtime (xhost) the game is started with: the one the user picked if it is
    /// there, else the bundled one, else the workspace's.
    static func runtimePath(config: LauncherConfig, report: RomValidationReport?, rootURL: URL) -> String {
        let fm = FileManager.default
        if let custom = config.xhostBinaryPath, !custom.isEmpty, fm.isExecutableFile(atPath: custom) {
            return custom
        }
        return BundledRuntime.inspect().xhostPath
            ?? report?.defaultBinaryPath
            ?? rootURL.appendingPathComponent("wt/native/host/target/aarch64-apple-darwin/fast/xhost").path
    }

    static func buildPlan(config: LauncherConfig, report: RomValidationReport?, runNameOverride: String? = nil,
                          benchmark: BenchmarkLaunch? = nil, savesRoot: URL? = nil) throws -> LaunchPlan {
        guard let rootPath = config.dumpFolderPath, !rootPath.isEmpty else {
            throw LaunchError.invalidDumpFolder
        }
        if benchmark != nil, config.renderMode != .lit {
            throw BenchmarkError.notLit
        }
        let fm = FileManager.default
        let rootURL = URL(fileURLWithPath: rootPath, isDirectory: true)
        let exeURL = rootURL.appendingPathComponent("game_scarlett_master.exe")
        guard fm.fileExists(atPath: exeURL.path) else {
            throw LaunchError.missingExecutable(exeURL.path)
        }

        if let problem = renderSizeProblem(envValues: config.envValues) {
            throw LaunchError.renderSizeTooLarge(problem)
        }

        let bundled = BundledRuntime.inspect()
        let binaryPath = runtimePath(config: config, report: report, rootURL: rootURL)
        guard fm.isExecutableFile(atPath: binaryPath) else {
            throw LaunchError.missingBinary(binaryPath)
        }

        let runName = runNameOverride ?? generateRunName(config: config)
        var env: [String: String] = [:]

        // Always wire XH_METALIRCONVERTER so clean Macs without Apple's Metal Shader Converter package work out of the box
        if let converterPath = BundledRuntime.resolvedMetalConverterPath() {
            env["XH_METALIRCONVERTER"] = converterPath
        }

        // The Metal compiler for the game's ahead-of-time shaders, found on this Mac now (the
        // bundle carries no path to one). A value the user set, here or in the environment, stays.
        if (config.envValues["XH_METAL_COMPILER"] ?? "").isEmpty,
           (ProcessInfo.processInfo.environment["XH_METAL_COMPILER"] ?? "").isEmpty,
           let compiler = BundledRuntime.resolvedMetalCompilerPath() {
            env["XH_METAL_COMPILER"] = compiler
        }

        // Resolve save state directory
        let hostAnalysis = rootURL.appendingPathComponent("analysis/host", isDirectory: true)
        try? fm.createDirectory(at: hostAnalysis, withIntermediateDirectories: true)

        // The saves live in MetalVI's own Application Support folder. A save made where earlier
        // builds kept it (the game folder's analysis/host) is copied over the first time, never
        // moved: what is there stays as it is.
        let saves = savesRoot ?? LauncherConfig.savesURL
        let stateURL: URL
        if config.saveStateName.hasPrefix("backup:") {
            let backupName = String(config.saveStateName.dropFirst("backup:".count))
            let src = hostAnalysis.appendingPathComponent("draw_run/state_backup/\(backupName)")
            let earlier = hostAnalysis.appendingPathComponent("launcher_states/\(backupName)", isDirectory: true)
            let workingCopy = saves.appendingPathComponent("backups/\(backupName)", isDirectory: true)
            if !fm.fileExists(atPath: workingCopy.path) {
                try? fm.createDirectory(at: workingCopy.deletingLastPathComponent(), withIntermediateDirectories: true)
                if fm.fileExists(atPath: earlier.path) {
                    try? fm.copyItem(at: earlier, to: workingCopy)
                } else if fm.fileExists(atPath: src.path) {
                    try? fm.copyItem(at: src, to: workingCopy)
                }
            }
            stateURL = workingCopy
        } else {
            stateURL = saves.appendingPathComponent("user_state", isDirectory: true)
            if !fm.fileExists(atPath: stateURL.path) {
                let earlier = hostAnalysis.appendingPathComponent("user_state", isDirectory: true)
                let workspaceSeed = hostAnalysis.appendingPathComponent("draw_run/state_backup/state_after_y2")
                if fm.fileExists(atPath: earlier.path) {
                    try? fm.copyItem(at: earlier, to: stateURL)
                } else if fm.fileExists(atPath: workspaceSeed.path) {
                    try? fm.copyItem(at: workspaceSeed, to: stateURL)
                } else if let bundledSeed = bundled.seedStateDir, fm.fileExists(atPath: bundledSeed) {
                    try? fm.copyItem(atPath: bundledSeed, toPath: stateURL.path)
                }
                if !fm.fileExists(atPath: stateURL.path) {
                    try? fm.createDirectory(at: stateURL, withIntermediateDirectories: true)
                }
            }
        }
        env["XH_STATE_DIR"] = stateURL.path
        // play.sh's name for the game program. xhost itself takes the program as its first
        // argument (below); the variable is set so the environment reads as play.sh's does.
        env["XH_GAME_EXE"] = exeURL.path

        // The game's prepared shaders: MetalVI's own ShaderCache folder in its data folder.
        // Where earlier builds left shaders inside the game folder, the runtime looks there
        // too for what its own folder lacks, and leaves that folder as it is.
        let shaderCache = MetalVIData.shaderCacheURL
        env["XH_SHADER_METAL_CACHE"] = shaderCache.path
        if ShaderStore.earlierHoldsFiles(dumpFolder: rootPath) {
            env["XH_SHADER_METAL_CACHE_ALSO"] = ShaderStore.earlierURL(dumpFolder: rootPath).path
        }

        let directBindVal = (config.envValues["XH_GPU_DIRECT_BIND"] ?? "all").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let directBindOn = !["", "0", "off", "false", "no"].contains(directBindVal)

        // Apply all catalog env vars
        for def in EnvCatalog.all {
            let val = config.envValues[def.key] ?? def.recommendedValue
            if def.key == "XH_USE_NATIVE_METALLIB" {
                let wsDirect = rootURL.appendingPathComponent("analysis/shaders/native-metallib-81-direct").path
                let wsMirror81 = rootURL.appendingPathComponent("analysis/shaders/native-metallib-81").path
                let wsMirrorPlay = rootURL.appendingPathComponent("analysis/shaders/native-metallib-play").path
                if val == "1" {
                    if directBindOn {
                        if let bundledDirect = bundled.nativeMetallibDirectDir {
                            env["XH_GPU_METALLIB_DIR"] = bundledDirect
                        } else if fm.fileExists(atPath: wsDirect) {
                            env["XH_GPU_METALLIB_DIR"] = wsDirect
                        } else {
                            env["XH_GPU_METALLIB_DIR"] = ""
                        }
                    } else {
                        if let bundledMirror = bundled.nativeMetallibMirrorDir {
                            env["XH_GPU_METALLIB_DIR"] = bundledMirror
                        } else if fm.fileExists(atPath: wsMirror81) {
                            env["XH_GPU_METALLIB_DIR"] = wsMirror81
                        } else if fm.fileExists(atPath: wsMirrorPlay) {
                            env["XH_GPU_METALLIB_DIR"] = wsMirrorPlay
                        } else {
                            env["XH_GPU_METALLIB_DIR"] = ""
                        }
                    }
                } else {
                    env["XH_GPU_METALLIB_DIR"] = ""
                }
                continue
            }
            if (def.key == "XH_STATS" || def.key == "XH_DUMP_THREADS") && (val == "0" || val.isEmpty) {
                continue
            }
            if def.key == "XH_GPU_TIMES" && (val == "0" || val.lowercased() == "off" || val.isEmpty) {
                continue
            }
            if def.omitWhenEmpty && val.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                continue
            }
            if def.key == "XH_GPU_DRAWN_LIST" {
                // The list of materials drawn with: a file beside the prepared shaders, in
                // MetalVI's data folder (the runtime takes the file's path, not a switch).
                if val == "1" {
                    env[def.key] = shaderCache.appendingPathComponent("drawn-pipelines.list").path
                }
                continue
            }
            if def.key == "XH_TITLE_RENDER_SCALE", DisplayInfo.isNative(config.envValues["XH_GPU_UPSCALER"] ?? "") {
                // No upscaler: the game renders at the screen resolution itself.
                env[def.key] = "1.0"
                continue
            }
            env[def.key] = val
        }

        // Prebuilt hand-written kernels this Mac's Metal refuses (built for a newer macOS):
        // left out, so their programs run as the runtime's own translations instead of
        // being skipped. Direct bind is turned off with them: runs with direct bind on and
        // no prebuilt kernels presented a black screen, runs with it off drew the opening
        // cutscene. Frame generation stays as chosen: it uses MetalFX's frame interpolator,
        // not the prebuilt kernels. The reason is shown under Advanced & Tools. A custom
        // variable set on the Advanced page still wins (applied below).
        if let dir = env["XH_GPU_METALLIB_DIR"], !dir.isEmpty, KernelSetProbe.refusal(folder: dir) != nil {
            env["XH_GPU_METALLIB_DIR"] = ""
            env["XH_USE_NATIVE_METALLIB"] = "0"
            if directBindOn {
                env["XH_GPU_DIRECT_BIND"] = "0"
            }
        }

        // 16 GB Macs: Series S unless a console profile was chosen (the catalog
        // recommends it; this covers a configuration that left it empty).
        if MacInfo.hasSixteenGBOrLess, (env["XH_CONSOLE_MODE"] ?? "").isEmpty {
            env["XH_CONSOLE_MODE"] = MemoryDefaults.consoleMode
        }

        // Keyboard and mouse controls (the Controls page; not in the settings catalog).
        for key in [KeyBindings.mapKey, KeyBindings.sensitivityKey, KeyBindings.invertKey, KeyBindings.mouseLookKey, KeyBindings.releaseKey] {
            if let value = config.envValues[key]?.trimmingCharacters(in: .whitespacesAndNewlines), !value.isEmpty {
                env[key] = value
            }
        }

        // Render mode overrides (mirrors play.sh case "$1")
        switch config.renderMode {
        case .lit:
            env["XH_GPU_WIREFRAME"] = "0"
        case .wire:
            env["XH_GPU_WIREFRAME"] = "1"
            env["XH_GPU_RT"] = "off"
            env["XH_GPU_UPSCALER"] = "off"
            env["XH_GPU_FRAMEGEN"] = "off"
        case .solid:
            env["XH_GPU_VIEW"] = "solid"
        case .null:
            env["XH_GPU"] = "null"
        }

        // Custom user-defined env vars
        for custom in config.customEnvVars where custom.enabled {
            let k = custom.key.trimmingCharacters(in: .whitespacesAndNewlines)
            // In a benchmark the overlay alone decides its allowlisted keys; ordinary
            // launches apply every enabled entry, as before.
            if !k.isEmpty, !(benchmark != nil && BenchmarkLaunch.allowed.contains(k)) {
                env[k] = custom.value
            }
        }

        // A benchmark's settings: allowlisted, for this one process only.
        if let benchmark {
            try benchmark.prepare()
            let overlay = benchmark.overlay()
            for k in BenchmarkLaunch.allowed where overlay[k] == nil {
                env.removeValue(forKey: k)
            }
            for (k, v) in overlay {
                env[k] = v
            }
        }

        // The game's own FidelityFX upscaler (XH_GPU_UPSCALER=off, or unset without MetalFX frame
        // generation) only runs at a 1920x1080 output: at any other the game stops on a division
        // by zero about a minute in. There the native copy runs instead (the game renders at the
        // output size), or MetalFX where that size is larger than the game has rendered at.
        // The runtime applies the same rule when started without the launcher.
        if let instead = Self.upscalerFallback(env: env) {
            env["XH_GPU_UPSCALER"] = instead
        }

        // Recording / Log setup
        let logPath: String
        var runDirPath: String? = nil
        var screenshotDirPath: String? = nil

        if let benchmark {
            runDirPath = benchmark.runDirectory.path
            screenshotDirPath = env["XH_GPU_SCREENSHOT"]
            logPath = benchmark.runDirectory.appendingPathComponent("run.log").path
        } else if config.recordNextRun {
            let runDir = hostAnalysis.appendingPathComponent("launcher_runs/\(runName)", isDirectory: true)
            let shotsDir = runDir.appendingPathComponent("screenshots", isDirectory: true)
            try? fm.createDirectory(at: shotsDir, withIntermediateDirectories: true)
            runDirPath = runDir.path
            screenshotDirPath = shotsDir.path
            logPath = runDir.appendingPathComponent("run.log").path
            env["XH_GPU_SCREENSHOT"] = shotsDir.path
            if env["XH_STATS"] == nil {
                env["XH_STATS"] = "5"
            }
        } else {
            logPath = hostAnalysis.appendingPathComponent("user_run.log").path
        }

        // Build clean CLI preview
        let sortedKeys = env.keys.sorted()
        let envPrefix = sortedKeys.map { k in
            let v = env[k] ?? ""
            let escaped = v.contains(" ") || v.isEmpty ? "\"\(v)\"" : v
            return "\(k)=\(escaped)"
        }.joined(separator: " \\\n  ")
        let cliPreview = "\(envPrefix) \\\n  \"\(binaryPath)\" \"\(exeURL.path)\" > \"\(logPath)\" 2>&1"

        return LaunchPlan(
            binaryPath: binaryPath,
            exePath: exeURL.path,
            workingDirectory: rootPath,
            environment: env,
            logPath: logPath,
            runName: runName,
            runDirectory: runDirPath,
            screenshotDir: screenshotDirPath,
            cliPreview: cliPreview
        )
    }

    /// Spawns xhost completely detached from the launcher process group so the launcher can quit
    /// immediately with 0% RAM/CPU usage while the game stays running. Returns the spawned game PID.
    /// The game's environment: MetalVI's own, then the plan's. Ordinary launches behave as
    /// before. A benchmark first drops the allowlisted keys from what it inherits, so its
    /// case values are exact.
    static func childEnvironment(inherited: [String: String], planned: [String: String], benchmark: BenchmarkLaunch?) -> [String: String] {
        var env = inherited
        if benchmark != nil {
            for k in BenchmarkLaunch.allowed {
                env.removeValue(forKey: k)
            }
        }
        env.merge(planned) { _, new in new }
        return env
    }

    static func launchDetached(plan: LaunchPlan, environment: [String: String]) throws -> pid_t {
        let fm = FileManager.default
        let logURL = URL(fileURLWithPath: plan.logPath)
        try? fm.createDirectory(at: logURL.deletingLastPathComponent(), withIntermediateDirectories: true)

        // If recording, save env.txt and reproduce.sh right alongside run.log
        if let runDir = plan.runDirectory {
            let dirURL = URL(fileURLWithPath: runDir, isDirectory: true)
            // Every XH_ variable the process receives, inherited ones included.
            let seen = environment.filter { $0.key.hasPrefix("XH_") }
            let envText = seen.keys.sorted().map { "\($0)=\(seen[$0] ?? "")" }.joined(separator: "\n") + "\n"
            try? envText.write(to: dirURL.appendingPathComponent("run.env"), atomically: true, encoding: .utf8)

            let reproScript = "#!/bin/sh\n# Auto-generated by MetalVI for run \(plan.runName)\nset -e\ncd \"\(plan.workingDirectory)\"\n\(plan.cliPreview)\n"
            let reproURL = dirURL.appendingPathComponent("reproduce.sh")
            try? reproScript.write(to: reproURL, atomically: true, encoding: .utf8)
            try? fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: reproURL.path)
        }

        // Use /bin/sh to launch a detached background child and echo its PID cleanly.
        // Redirecting stdin/stdout/stderr away from pipes guarantees zero dependency on parent launcher!
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/sh")
        process.currentDirectoryURL = URL(fileURLWithPath: plan.workingDirectory)

        process.environment = environment

        let shellCmd = """
        nohup "$1" "$2" > "$3" 2>&1 </dev/null &
        echo $!
        """
        process.arguments = ["-c", shellCmd, "_", plan.binaryPath, plan.exePath, plan.logPath]

        let pidPipe = Pipe()
        process.standardOutput = pidPipe
        process.standardError = Pipe()

        do {
            try process.run()
            process.waitUntilExit()
        } catch {
            throw LaunchError.failedToSpawn(error.localizedDescription)
        }

        let data = pidPipe.fileHandleForReading.readDataToEndOfFile()
        let pidStr = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard let pid = pid_t(pidStr), pid > 0 else {
            throw LaunchError.failedToSpawn("Spawn helper did not return a valid game PID.")
        }
        return pid
    }

    /// How far a game that was just started has come, read from its log: its own lines
    /// for the window the title asked for and for the window shown on screen.
    enum StartSign {
        case nothingYet
        case titleStarted
        case windowOpen
    }

    static func startSign(logPath: String) -> StartSign {
        guard let handle = FileHandle(forReadingAtPath: logPath) else { return .nothingYet }
        defer { try? handle.close() }
        let data = (try? handle.read(upToCount: 256 * 1024)) ?? Data()
        let text = String(decoding: data, as: UTF8.self)
        if text.contains("[xhost] window 0x") || text.contains("presenting to the window") { return .windowOpen }
        if text.contains("CreateWindowExA") { return .titleStarted }
        return text.isEmpty ? .nothingYet : .titleStarted
    }

    /// The last line of a log without its colour codes, for a message about a game that
    /// stopped right after it started.
    static func lastLogLine(logPath: String) -> String {
        guard let data = FileManager.default.contents(atPath: logPath) else { return "" }
        let text = String(decoding: data.suffix(4096), as: UTF8.self)
        let line = text.split(separator: "\n").last.map(String.init) ?? ""
        return line.replacingOccurrences(of: "\u{1B}\\[[0-9;]*m", with: "", options: .regularExpression)
    }
}
