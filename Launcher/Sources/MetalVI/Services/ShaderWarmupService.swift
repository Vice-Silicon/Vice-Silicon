import Foundation

/// The game's prepared shaders: where they are kept, and whether they were prepared for
/// the runtime in use.
enum ShaderStore {
    /// Where prior releases kept them: inside the game folder.
    static func earlierURL(dumpFolder: String) -> URL {
        URL(fileURLWithPath: dumpFolder, isDirectory: true)
            .appendingPathComponent("analysis/shaders/shader-metal-cache", isDirectory: true)
    }

    /// Whether that earlier folder still holds what earlier plays made. The runtime is then
    /// told to look there too (`XH_SHADER_METAL_CACHE_ALSO`): a shader missing in MetalVI's
    /// own folder is taken from it instead of being compiled again, and the earlier folder
    /// is left as it is.
    static func earlierHoldsFiles(dumpFolder: String) -> Bool {
        MetalVIData.holdsFiles(earlierURL(dumpFolder: dumpFolder))
    }

    /// What a warm-up pass leaves in the shader folder when it has run.
    struct Marker: Codable {
        var preparedAt: Date
        var seconds: Int
        var pipelines: Int
        /// The runtime the pass ran with: shaders are prepared per runtime build.
        var runtime: String
        var finished: Bool
        /// How many times the game was started for it (absent in markers of earlier builds).
        var passes: Int?
        /// Passes the game ended by itself, and what the last such ending was.
        var restarts: Int?
        var lastEnding: String?
    }

    /// The list of materials drawn with (`XH_GPU_DRAWN_LIST`), beside the prepared shaders.
    static var drawnListURL: URL { MetalVIData.shaderCacheURL.appendingPathComponent("drawn-pipelines.list") }

    /// How many entries that list holds (one a line).
    static func drawnListEntries() -> Int {
        guard let data = try? Data(contentsOf: drawnListURL) else { return 0 }
        return data.reduce(0) { $1 == 0x0A ? $0 + 1 : $0 }
    }

    /// The warm-up's state in a few lines, for a run dump.
    static func summaryLines(binaryPath: String?) -> [String] {
        var lines: [String] = []
        if let m = marker() {
            let sameRuntime = binaryPath.map { m.runtime == runtimeIdentity(binaryPath: $0) }
            lines.append("- Warm-up: **\(m.finished ? "finished" : "not finished")**, \(ISO8601DateFormatter().string(from: m.preparedAt)), \(m.seconds) s, \(m.pipelines) pipelines")
            lines.append("- Game starts: \(m.passes.map(String.init) ?? "n/a") (ended by itself: \(m.restarts.map(String.init) ?? "n/a"))")
            if let ending = m.lastEnding, !ending.isEmpty { lines.append("- Last early ending: \(ending)") }
            lines.append("- For the runtime in use: \(sameRuntime.map { $0 ? "yes" : "NO (another build)" } ?? "unknown")")
        } else {
            lines.append("- Warm-up: **never run** in this data folder")
        }
        lines.append("- Materials remembered from earlier runs: \(drawnListEntries())")
        return lines
    }

    private static var markerURL: URL { MetalVIData.shaderCacheURL.appendingPathComponent("metalvi-warmup.json") }

    static func marker() -> Marker? {
        guard let data = try? Data(contentsOf: markerURL) else { return nil }
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        return try? decoder.decode(Marker.self, from: data)
    }

    static func write(_ marker: Marker) {
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        if let data = try? encoder.encode(marker) {
            try? data.write(to: markerURL, options: .atomic)
        }
    }

    /// What tells one runtime build from another: the binary's size and date. No path.
    static func runtimeIdentity(binaryPath: String) -> String {
        let attributes = try? FileManager.default.attributesOfItem(atPath: binaryPath)
        let size = (attributes?[.size] as? NSNumber)?.int64Value ?? 0
        let date = (attributes?[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
        return "\(size)-\(Int(date))"
    }

    enum State: Equatable {
        /// Never prepared in this data folder.
        case notPrepared
        /// Prepared, but for another runtime build (an updated MetalVI).
        case otherRuntime
        case prepared(Date)
        /// A pass that was stopped, or ended early: what it made is kept.
        case partly(Date)

        var isPrepared: Bool {
            switch self {
            case .prepared, .partly: return true
            case .notPrepared, .otherRuntime: return false
            }
        }
    }

    static func state(binaryPath: String?) -> State {
        guard let marker = marker() else { return .notPrepared }
        if let binaryPath, marker.runtime != runtimeIdentity(binaryPath: binaryPath) { return .otherRuntime }
        return marker.finished ? .prepared(marker.preparedAt) : .partly(marker.preparedAt)
    }
}

/// The warm-up pass: before the first play, the game's opening is run once where nobody
/// sees or hears it, so that the shaders it needs are translated and compiled ahead of
/// time instead of during play.
///
/// The game's shaders exist only inside the game's own files and reach the runtime while
/// the game runs, so the pass is a real run of the game: no window, no sound, no
/// controller, a new game started by scripted key presses from a throwaway copy of the
/// starting save, with the settings the user plays with. Everything it compiles lands in
/// MetalVI's `ShaderCache`; its save is thrown away. It covers what the pass reaches (the
/// start-up, the menus, the opening scenes); places first seen later still compile their
/// shaders at first sight.
///
/// On a Mac that has compiled nothing yet, the frame in which the game enters its world can
/// take longer than the game's own watchdog allows (30 seconds), and the game then ends
/// itself. What it compiled until then is kept (shaders are saved as they are made, the
/// list of drawn materials every two seconds), so the pass starts the game again and the
/// next start gets further. It goes on until a start runs its whole time, or two starts in
/// a row add nothing, or `maxPasses` starts were made.
enum ShaderWarmupService {
    enum Stage: Equatable {
        case checking
        case warming
        case finishing
    }

    struct Progress: Equatable {
        var stage: Stage
        /// 0...1 over the whole task.
        var fraction: Double
        var detail: String
        var elapsed: Int = 0
        var cap: Int = 0
        var pipelines: Int = 0
        /// Which start of the game this is (from 1), and why the one before ended.
        var pass: Int = 1
        var note: String = ""
        /// The game's latest lines, as a terminal would show them.
        var logLines: [String] = []
    }

    enum Outcome {
        case finished(seconds: Int, pipelines: Int, passes: Int)
        case stopped(seconds: Int, pipelines: Int)
        /// The game ended by itself before the time was up, in every start made.
        case endedEarly(seconds: Int, pipelines: Int, passes: Int, lastLine: String)
        case failed(String)
    }

    /// How long the pass runs unless stopped: the start-up, the menus and the opening
    /// scenes of a new game.
    static let defaultSeconds = 420

    /// At most so many starts of the game in one warm-up.
    static let maxPasses = 6

    /// Enter every five seconds through the start-up screens and the menu into a new game;
    /// after that the opening plays by itself (as the test runs' own script does).
    static let keys = stride(from: 15, through: 75, by: 5).map { "\($0):Enter" }.joined(separator: ",")

    /// A game already running on this Mac (two at once do not fit in memory).
    static func gameIsRunning() -> Bool {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/pgrep")
        process.arguments = ["-f", "game_scarlett_master[.]exe"]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        guard (try? process.run()) != nil else { return false }
        process.waitUntilExit()
        return process.terminationStatus == 0
    }

    /// Runs the whole task on the calling thread (not the main one).
    static func run(
        config: LauncherConfig,
        report: RomValidationReport?,
        seconds cap: Int = defaultSeconds,
        isCancelled: @escaping () -> Bool,
        progress: @escaping (Progress) -> Void
    ) -> Outcome {
        let fm = FileManager.default
        progress(Progress(stage: .checking, fraction: 0, detail: "Checking the game and the runtime…"))
        guard let dump = config.dumpFolderPath, !dump.isEmpty else {
            return .failed(LaunchError.invalidDumpFolder.localizedDescription)
        }
        if gameIsRunning() {
            return .failed("The game is running. Close it first: two at once do not fit in memory.")
        }

        let own = MetalVIData.shaderCacheURL
        let base = 0.0

        // The pass itself.
        var quiet = config
        quiet.recordNextRun = false
        let plan: LaunchPlan
        do {
            plan = try GameLauncherService.buildPlan(config: quiet, report: report, runNameOverride: "warmup")
        } catch {
            return .failed(error.localizedDescription)
        }
        let work = MetalVIData.warmupURL
        let state = work.appendingPathComponent("state", isDirectory: true)
        try? fm.removeItem(at: state)
        let bundledSeed = BundledRuntime.inspect().seedStateDir
        let workspaceSeed = URL(fileURLWithPath: dump).appendingPathComponent("analysis/host/draw_run/state_backup/state_after_y2").path
        if let seed = [bundledSeed, workspaceSeed].compactMap({ $0 }).first(where: { fm.fileExists(atPath: $0) }) {
            try? fm.copyItem(atPath: seed, toPath: state.path)
        }
        if !fm.fileExists(atPath: state.path) {
            try? fm.createDirectory(at: state, withIntermediateDirectories: true)
        }
        defer { try? fm.removeItem(at: state) }

        var env = ProcessInfo.processInfo.environment
        for (k, v) in plan.environment { env[k] = v }
        env["XH_SHADER_METAL_CACHE"] = own.path
        env["XH_STATE_DIR"] = state.path
        env["XH_WINDOW"] = "0"
        env["XH_AUDIO"] = "0"
        env["XH_CONTROLLER"] = "0"
        env["XH_KEYS"] = keys
        env["XH_STATS"] = "5"
        env["XH_GPU_FRAMEGEN"] = "off"
        for key in ["XH_GPU_SCREENSHOT", "XH_GPU_SCREENSHOT_PAIR", "XH_DUMP_THREADS", "XH_GPU_TIMES"] {
            env.removeValue(forKey: key)
        }

        // The materials drawn with are remembered whatever the play settings say: the next
        // start makes them while loading instead of in the frame that first draws them.
        env["XH_GPU_DRAWN_LIST"] = ShaderStore.drawnListURL.path

        let logURL = work.appendingPathComponent("warmup.log")
        let began = Date()
        var pipelines = 0
        var pass = 0
        var restarts = 0
        var stalls = 0
        var note = ""
        var ending = ""
        var stoppedByUser = false
        var ranItsTime = false

        while pass < maxPasses {
            pass += 1
            // Each start's log is kept beside the latest one (warmup-1.log, …).
            if pass > 1 {
                let kept = work.appendingPathComponent("warmup-\(pass - 1).log")
                try? fm.removeItem(at: kept)
                try? fm.moveItem(at: logURL, to: kept)
            }
            fm.createFile(atPath: logURL.path, contents: nil)
            guard let log = try? FileHandle(forWritingTo: logURL) else {
                return .failed("MetalVI cannot write the warm-up log in \(MetalVIData.display(work)).")
            }
            defer { try? log.close() }

            let drawnBefore = ShaderStore.drawnListEntries()
            let process = Process()
            process.executableURL = URL(fileURLWithPath: plan.binaryPath)
            process.arguments = [plan.exePath]
            process.currentDirectoryURL = URL(fileURLWithPath: plan.workingDirectory)
            process.environment = env
            process.standardInput = FileHandle.nullDevice
            process.standardOutput = log
            process.standardError = log
            do {
                try process.run()
            } catch {
                return .failed(LaunchError.failedToSpawn(error.localizedDescription).localizedDescription)
            }

            setRunning(process.processIdentifier)
            let started = Date()
            var passPipelines = 0
            while process.isRunning {
                Thread.sleep(forTimeInterval: 1.0)
                let elapsed = Int(Date().timeIntervalSince(started))
                let text = cleaned(tail(logURL: logURL))
                passPipelines = max(passPipelines, pipelinesUsed(in: text))
                progress(Progress(
                    stage: .warming,
                    fraction: base + (0.98 - base) * min(1.0, Double(elapsed) / Double(cap)),
                    detail: passPipelines > 0 ? "\(passPipelines) shader pipelines ready" : "Starting the game unseen…",
                    elapsed: elapsed,
                    cap: cap,
                    pipelines: max(pipelines, passPipelines),
                    pass: pass,
                    note: note,
                    logLines: terminalLines(text)
                ))
                if isCancelled() { stoppedByUser = true }
                if stoppedByUser || elapsed >= cap {
                    end(process)
                    break
                }
            }
            process.waitUntilExit()
            setRunning(0)
            let passSeconds = Int(Date().timeIntervalSince(started))
            let text = cleaned(tail(logURL: logURL))
            passPipelines = max(passPipelines, pipelinesUsed(in: text))
            let gained = passPipelines > pipelines || ShaderStore.drawnListEntries() > drawnBefore
            pipelines = max(pipelines, passPipelines)

            if stoppedByUser { break }
            if passSeconds >= cap - 2 { ranItsTime = true; break }

            // The game ended by itself. Start it again while that still adds something.
            restarts += 1
            ending = endingReason(text, after: passSeconds)
            stalls = gained ? 0 : stalls + 1
            if stalls >= 2 || pass >= maxPasses { break }
            note = "Start \(pass) ended after \(passSeconds) s (\(ending)). What it compiled is kept; starting again."
            progress(Progress(
                stage: .warming, fraction: base, detail: "Starting the game again…",
                elapsed: 0, cap: cap, pipelines: pipelines, pass: pass + 1, note: note, logLines: terminalLines(text)
            ))
            // (The memory of the game that ended is given back before the next one asks.)
            Thread.sleep(forTimeInterval: 3.0)
            if isCancelled() { stoppedByUser = true; break }
        }

        let seconds = Int(Date().timeIntervalSince(began))
        progress(Progress(stage: .finishing, fraction: 0.99, detail: "Finishing…", elapsed: seconds, cap: cap, pipelines: pipelines, pass: pass, note: note))

        // A pass counts once the game got far enough to have drawn with its shaders.
        if pipelines > 0 {
            ShaderStore.write(ShaderStore.Marker(
                preparedAt: Date(),
                seconds: seconds,
                pipelines: pipelines,
                runtime: ShaderStore.runtimeIdentity(binaryPath: plan.binaryPath),
                finished: ranItsTime,
                passes: pass,
                restarts: restarts,
                lastEnding: ending.isEmpty ? nil : ending
            ))
        }
        if stoppedByUser { return .stopped(seconds: seconds, pipelines: pipelines) }
        if !ranItsTime {
            return .endedEarly(seconds: seconds, pipelines: pipelines, passes: pass, lastLine: ending.isEmpty ? lastLine(logURL: logURL) : ending)
        }
        return .finished(seconds: seconds, pipelines: pipelines, passes: pass)
    }

    /// Why the game ended by itself, from its log.
    static func endingReason(_ text: String, after seconds: Int) -> String {
        if text.contains("UNHANDLED guest exception") {
            // The game's own watchdog writes to address 0 from this function when a frame
            // took longer than 30 seconds: on a first run, the frame that enters the world.
            if text.contains("fn 0x23cf620") {
                return "the game's own watchdog: a frame took over 30 s while shaders were compiled"
            }
            let line = text.split(separator: "\n").last { $0.contains("raised at") }
            return "the game faulted" + (line.map { ": " + shortened(String($0)) } ?? "")
        }
        let last = text.split(separator: "\n").last.map { shortened(String($0)) } ?? ""
        return last.isEmpty ? "no last line" : "last line: \(last)"
    }

    /// A log line as the card shows it: no date, no home folder, not longer than the card.
    static func shortened(_ line: String, to limit: Int = 150) -> String {
        var s = line.replacingOccurrences(of: "^[0-9T:.\\-]+Z\\s+", with: "", options: .regularExpression)
        s = s.replacingOccurrences(of: NSHomeDirectory(), with: "~")
        s = s.replacingOccurrences(of: "victory_[a-z_]+::", with: "", options: .regularExpression)
        return s.count > limit ? String(s.prefix(limit - 1)) + "…" : s
    }

    /// The game's latest lines for the card.
    static func terminalLines(_ text: String, count: Int = 9) -> [String] {
        text.split(separator: "\n", omittingEmptySubsequences: true).suffix(count).map { shortened(String($0)) }
    }

    /// (The log's colour codes are not for the user, and stand between a counter's name
    /// and its value.)
    static func cleaned(_ text: String) -> String {
        text.replacingOccurrences(of: "\u{1B}\\[[0-9;]*m", with: "", options: .regularExpression)
    }

    private static let runningLock = NSLock()
    private static var runningPID: pid_t = 0

    private static func setRunning(_ pid: pid_t) {
        runningLock.lock(); runningPID = pid; runningLock.unlock()
    }

    /// Ends a pass that is running, at once (MetalVI is quitting).
    static func endRunningPass() {
        runningLock.lock(); let pid = runningPID; runningLock.unlock()
        if pid > 0 { kill(pid, SIGKILL) }
    }

    /// Ends the game: asked first, then made to.
    private static func end(_ process: Process) {
        process.terminate()
        let deadline = Date().addingTimeInterval(3)
        while process.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.1)
        }
        if process.isRunning {
            kill(process.processIdentifier, SIGKILL)
            process.waitUntilExit()
        }
    }

    private static func tail(logURL: URL, bytes: UInt64 = 96 * 1024) -> String {
        guard let handle = try? FileHandle(forReadingFrom: logURL) else { return "" }
        defer { try? handle.close() }
        let size = (try? handle.seekToEnd()) ?? 0
        try? handle.seek(toOffset: size > bytes ? size - bytes : 0)
        let data = (try? handle.readToEnd()) ?? Data()
        return String(decoding: data, as: UTF8.self)
    }

    /// The runtime's own count of the shader pipelines the game has drawn with so far
    /// (its statistics line, written every few seconds).
    static func pipelinesUsed(in text: String) -> Int {
        guard let range = text.range(of: "pipelines_used_so_far=", options: .backwards) else { return 0 }
        return Int(text[range.upperBound...].prefix { $0.isNumber }) ?? 0
    }

    private static func lastLine(logURL: URL) -> String {
        cleaned(tail(logURL: logURL, bytes: 8 * 1024)).split(separator: "\n").last.map { shortened(String($0)) } ?? ""
    }
}
