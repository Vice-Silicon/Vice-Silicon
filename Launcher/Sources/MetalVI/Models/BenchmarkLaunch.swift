import Foundation

/// One benchmark start. Its settings go into that one game process only: it is neither
/// Codable nor kept in `LauncherConfig`, so nothing of it outlives the launch it was made
/// for, whether that launch succeeds or fails. Ordinary launches are unaffected.
struct BenchmarkLaunch {
    enum Case: String, CaseIterable {
        case rtOff = "rt-off"
        case rtOffSpatial = "rt-off-spatial"
        case rtOffNoAmbient = "rt-off-no-ambient"
        case shadows = "rt-shadows"
        case fullRT = "rt-metal"

        var rt: String {
            switch self {
            case .rtOff, .rtOffSpatial, .rtOffNoAmbient: return "off"
            case .shadows: return "shadows"
            case .fullRT: return "metal"
            }
        }

        /// nil: `XH_GPU_AMBIENT` is left unset, so the runtime uses its own default (0.8,
        /// or 3.8 under full ray tracing). It is never set to "", which the runtime reads
        /// as Off (`ambient.rs` `parse`).
        var ambient: String? { self == .rtOffNoAmbient ? "off" : nil }
    }

    let testCase: Case
    /// Only read; copied into each run's own folder.
    let baselineState: URL
    /// Must not exist yet.
    let runDirectory: URL
    /// The `XH_KEYS` script, passed on unchanged.
    let keys: String
    /// 1...`longest` seconds from the start of the process.
    let seconds: Int

    static let longest = 300

    /// What every case shares: the SARC0015 replay's settings, with the Raw FPS preset's
    /// texture limit.
    static let shared: [String: String] = [
        "XH_CONSOLE_MODE": "0x60",
        "XH_TITLE_OUTPUT": "1280x720",
        "XH_TITLE_RENDER_SCALE": "0.6667",
        "XH_GPU_UPSCALER": "metalfx",
        "XH_GPU_FRAMEGEN": "off",
        "XH_GPU_TEXTURE_MAX": "256",
        "XH_GPU_HEAP_TEXTURE_MB": "1800",
        "XH_MEM_PIN_MAX_MB": "6500",
        "XH_STATS": "20",
    ]

    /// The only variables a benchmark sets. In a benchmark start, values for these keys
    /// from saved custom variables or the inherited environment are dropped.
    static let allowed: Set<String> = Set(shared.keys).union([
        "XH_GPU_RT", "XH_GPU_AMBIENT", "XH_METALFX_SPATIAL", "XH_KEYS", "XH_STATE_DIR",
        "XH_GPU_SCREENSHOT", "XH_GPU_SCREENSHOT_FROM_S",
    ])

    /// The only variables that may differ between two runs being compared.
    static let mayDiffer: Set<String> = ["XH_GPU_RT", "XH_GPU_AMBIENT", "XH_METALFX_SPATIAL", "XH_STATE_DIR", "XH_GPU_SCREENSHOT"]

    func overlay() -> [String: String] {
        var o = Self.shared
        o["XH_GPU_RT"] = testCase.rt
        o["XH_METALFX_SPATIAL"] = testCase == .rtOffSpatial ? "1" : "0"
        if let a = testCase.ambient { o["XH_GPU_AMBIENT"] = a }
        o["XH_KEYS"] = keys
        o["XH_STATE_DIR"] = runDirectory.appendingPathComponent("state").path
        o["XH_GPU_SCREENSHOT"] = runDirectory.appendingPathComponent("screenshots").path
        o["XH_GPU_SCREENSHOT_FROM_S"] = String(max(seconds - 5, 0))
        assert(Set(o.keys).isSubset(of: Self.allowed))
        return o
    }

    /// Copies the baseline save into this run's own folder. The baseline is only read; a
    /// run folder that already exists is refused, so no run starts from another's state.
    func prepare() throws {
        let fm = FileManager.default
        guard (1...Self.longest).contains(seconds) else { throw BenchmarkError.badLength(seconds) }
        guard fm.fileExists(atPath: baselineState.path) else { throw BenchmarkError.noBaseline(baselineState.path) }
        guard !fm.fileExists(atPath: runDirectory.path) else { throw BenchmarkError.runExists(runDirectory.path) }
        try fm.createDirectory(at: runDirectory.appendingPathComponent("screenshots"), withIntermediateDirectories: true)
        let state = runDirectory.appendingPathComponent("state")
        try fm.copyItem(at: baselineState, to: state)
        // gpu-*.txt are the runtime's per-run outputs, not state.
        for name in try fm.contentsOfDirectory(atPath: state.path) where name.hasPrefix("gpu-") && name.hasSuffix(".txt") {
            try fm.removeItem(at: state.appendingPathComponent(name))
        }
    }

    /// Whether two runs' recorded environments (their run.env files) differ only in the
    /// case. Scene comparisons also need matched input and viewpoint, which this does not
    /// establish.
    static func comparable(_ a: [String: String], _ b: [String: String]) -> Bool {
        Set(a.keys).union(b.keys).subtracting(mayDiffer).allSatisfy { a[$0] == b[$0] }
    }
}

enum BenchmarkError: LocalizedError {
    case badLength(Int)
    case noBaseline(String)
    case runExists(String)
    case notLit

    var errorDescription: String? {
        switch self {
        case .badLength(let s): return "A benchmark runs 1–\(BenchmarkLaunch.longest) s, not \(s) s."
        case .noBaseline(let p): return "No baseline save at \(p)."
        case .runExists(let p): return "\(p) already exists; each run needs a new folder."
        case .notLit: return "Benchmarks run in the Lit render mode only."
        }
    }
}

/// Whether a benchmark's timed stop still applies: only to the start it was scheduled
/// for, never to a later one (which has a new ID, even if its process id is reused).
enum BenchmarkStop {
    static func shouldStop(scheduled: UUID, pid: pid_t, active: (id: UUID, pid: pid_t)?, running: pid_t?) -> Bool {
        guard let active else { return false }
        return active.id == scheduled && active.pid == pid && running == pid
    }
}

/// The start sequence: build the plan, compose the environment, start the process. Tests
/// inject the environment source, the process start and the saves folder.
struct LaunchRunner {
    var inherited: () -> [String: String] = { ProcessInfo.processInfo.environment }
    var spawn: (LaunchPlan, [String: String]) throws -> pid_t = { plan, env in
        try GameLauncherService.launchDetached(plan: plan, environment: env)
    }
    var savesRoot: URL? = nil

    func start(config: LauncherConfig, report: RomValidationReport?, benchmark: BenchmarkLaunch? = nil) throws -> (plan: LaunchPlan, pid: pid_t) {
        let plan = try GameLauncherService.buildPlan(config: config, report: report, benchmark: benchmark, savesRoot: savesRoot)
        let env = GameLauncherService.childEnvironment(inherited: inherited(), planned: plan.environment, benchmark: benchmark)
        return (plan, try spawn(plan, env))
    }
}
