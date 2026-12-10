import Foundation
import Testing
@testable import MetalVI

// Every test works in fresh temporary folders: a stand-in game folder (an empty
// game_scarlett_master.exe), /usr/bin/true as the runtime, and its own saves folder.
// No process is started: the process start is injected.

private func temp() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent("metalvi-bench-\(UUID().uuidString)", isDirectory: true)
}

private func bench(_ c: BenchmarkLaunch.Case, run: URL = temp(), base: URL, seconds: Int = 60) -> BenchmarkLaunch {
    BenchmarkLaunch(testCase: c, baselineState: base, runDirectory: run, keys: "15:Enter", seconds: seconds)
}

private func folder() throws -> URL {
    let url = temp()
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    return url
}

/// A baseline save with one state file and one per-run output.
private func baseline() throws -> URL {
    let base = try folder()
    try Data("save".utf8).write(to: base.appendingPathComponent("slot0"))
    try Data("out".utf8).write(to: base.appendingPathComponent("gpu-programs.txt"))
    return base
}

/// Settings with two deliberate custom entries that overlap the benchmark's keys.
private func config() throws -> LauncherConfig {
    let dump = try folder()
    FileManager.default.createFile(atPath: dump.appendingPathComponent("game_scarlett_master.exe").path, contents: Data())
    var cfg = LauncherConfig()
    cfg.dumpFolderPath = dump.path
    cfg.xhostBinaryPath = "/usr/bin/true"
    cfg.envValues["XH_METAL_COMPILER"] = "/usr/bin/true" // no compiler search in tests
    cfg.customEnvVars = [
        CustomEnvVar(key: "XH_KEYS", value: "user-script"),
        CustomEnvVar(key: "XH_GPU_AMBIENT", value: "1.2"),
    ]
    return cfg
}

private final class Starts {
    var environments: [[String: String]] = []
    var fail = false
}

private func runner(_ starts: Starts, saves: URL) -> LaunchRunner {
    LaunchRunner(
        inherited: { ["HOME": "/h", "XH_GPU_AMBIENT": "2.0"] },
        spawn: { _, env in
            starts.environments.append(env)
            if starts.fail { throw LaunchError.failedToSpawn("injected") }
            return 4242
        },
        savesRoot: saves
    )
}

private func json(_ cfg: LauncherConfig) throws -> Data {
    let e = JSONEncoder()
    e.outputFormatting = [.sortedKeys]
    return try e.encode(cfg)
}

/// The environment of a normal start from a fresh runner, nothing started before it.
private func freshNormal(_ cfg: LauncherConfig, saves: URL) throws -> [String: String] {
    let s = Starts()
    _ = try runner(s, saves: saves).start(config: cfg, report: nil)
    return s.environments[0]
}

// MARK: - Ordinary launches keep their behaviour

@Test func customEntriesKeepWorkingInNormalLaunch() throws {
    let cfg = try config()
    let env = try freshNormal(cfg, saves: try folder())
    #expect(env["XH_KEYS"] == "user-script")
    #expect(env["XH_GPU_AMBIENT"] == "1.2") // a saved entry beats the inherited 2.0, as before
    #expect(env["HOME"] == "/h")
}

// MARK: - Start sequences

@Test func failedStartThenNormalLaunch() throws {
    let cfg = try config()
    let saves = try folder()
    let before = try json(cfg)
    let s = Starts()
    let r = runner(s, saves: saves)

    s.fail = true
    #expect(throws: LaunchError.self) {
        _ = try r.start(config: cfg, report: nil, benchmark: bench(.rtOff, base: try baseline()))
    }
    s.fail = false
    _ = try r.start(config: cfg, report: nil)

    #expect(s.environments.count == 2)
    #expect(s.environments[1] == (try freshNormal(cfg, saves: saves)))
    #expect(try json(cfg) == before)
}

@Test func successfulBenchmarkThenNormalLaunch() throws {
    let cfg = try config()
    let saves = try folder()
    let before = try json(cfg)
    let s = Starts()
    let r = runner(s, saves: saves)

    let (plan, pid) = try r.start(config: cfg, report: nil, benchmark: bench(.rtOff, base: try baseline()))
    #expect(pid == 4242)
    _ = try r.start(config: cfg, report: nil)

    let b = s.environments[0]
    #expect(b["XH_KEYS"] == "15:Enter")
    #expect(b["XH_GPU_AMBIENT"] == nil) // inherited 2.0 and saved 1.2 both dropped
    #expect(b["XH_GPU_RT"] == "off")
    #expect(plan.logPath.hasSuffix("/run.log") && plan.runDirectory != nil)

    #expect(s.environments[1] == (try freshNormal(cfg, saves: saves)))
    #expect(s.environments[1]["XH_KEYS"] == "user-script")
    #expect(try json(cfg) == before)
}

@Test func benchmarkCaseValuesAreExact() throws {
    let cfg = try config()
    let saves = try folder()
    for c in BenchmarkLaunch.Case.allCases {
        let s = Starts()
        _ = try runner(s, saves: saves).start(config: cfg, report: nil, benchmark: bench(c, base: try baseline()))
        let env = s.environments[0]
        #expect(env["XH_GPU_RT"] == c.rt)
        #expect(env["XH_GPU_AMBIENT"] == (c == .rtOffNoAmbient ? "off" : nil))
        for k in BenchmarkLaunch.allowed { #expect(env[k] != "") }
    }
}

@Test func benchmarkNeverWritesTheProcessEnvironment() throws {
    let before = ProcessInfo.processInfo.environment
    let s = Starts()
    _ = try runner(s, saves: try folder()).start(config: try config(), report: nil, benchmark: bench(.fullRT, base: try baseline()))
    #expect(ProcessInfo.processInfo.environment["XH_KEYS"] == before["XH_KEYS"])
    #expect(ProcessInfo.processInfo.environment["XH_GPU_AMBIENT"] == before["XH_GPU_AMBIENT"])
}

// MARK: - The timed stop

@Test func stopTargetsOnlyItsOwnStart() {
    let id = UUID()
    #expect(BenchmarkStop.shouldStop(scheduled: id, pid: 10, active: (id, 10), running: 10))
    // no start running
    #expect(!BenchmarkStop.shouldStop(scheduled: id, pid: 10, active: nil, running: nil))
    // a later start that reuses the process id
    #expect(!BenchmarkStop.shouldStop(scheduled: id, pid: 10, active: (UUID(), 10), running: 10))
    // a later start with another process id
    #expect(!BenchmarkStop.shouldStop(scheduled: id, pid: 10, active: (UUID(), 11), running: 11))
    // the benchmark's game already ended
    #expect(!BenchmarkStop.shouldStop(scheduled: id, pid: 10, active: (id, 10), running: nil))
}

// MARK: - Overlay and state

@Test func overlayStaysInAllowlistAndNeverSetsEmpty() throws {
    for c in BenchmarkLaunch.Case.allCases {
        let o = bench(c, base: temp()).overlay()
        #expect(Set(o.keys).isSubset(of: BenchmarkLaunch.allowed))
        #expect(!o.values.contains(""))
    }
}

@Test func clonesAreIdenticalAndBaselineUntouched() throws {
    let fm = FileManager.default
    let base = try baseline()
    let a = temp(), b = temp()
    try bench(.rtOff, run: a, base: base).prepare()
    try bench(.fullRT, run: b, base: base).prepare()
    let la = try fm.contentsOfDirectory(atPath: a.appendingPathComponent("state").path).sorted()
    let lb = try fm.contentsOfDirectory(atPath: b.appendingPathComponent("state").path).sorted()
    #expect(la == ["slot0"])
    #expect(la == lb)
    #expect(fm.contentsEqual(atPath: a.appendingPathComponent("state/slot0").path,
                             andPath: b.appendingPathComponent("state/slot0").path))
    #expect(fm.fileExists(atPath: base.appendingPathComponent("gpu-programs.txt").path))
}

@Test func failedPrepareLeavesNothingBehind() throws {
    let fm = FileManager.default
    let run = temp()
    #expect(throws: BenchmarkError.self) { try bench(.rtOff, run: run, base: temp()).prepare() }
    #expect(!fm.fileExists(atPath: run.path))
    let base = try baseline()
    try bench(.rtOff, run: run, base: base).prepare()
    #expect(throws: BenchmarkError.self) { try bench(.rtOff, run: run, base: base).prepare() }
    #expect(fm.fileExists(atPath: run.appendingPathComponent("state/slot0").path))
}

@Test(arguments: [0, 301]) func lengthIsCapped(seconds: Int) throws {
    let base = try baseline()
    #expect(throws: BenchmarkError.self) { try bench(.rtOff, base: base, seconds: seconds).prepare() }
}

@Test func comparableOnlyByCase() {
    let a = ["XH_GPU_RT": "off", "XH_KEYS": "15:Enter", "XH_GPU_TEXTURE_MAX": "256", "XH_STATE_DIR": "/a"]
    var b = a
    b["XH_GPU_RT"] = "metal"; b["XH_STATE_DIR"] = "/b"; b["XH_GPU_AMBIENT"] = "off"
    #expect(BenchmarkLaunch.comparable(a, b))
    var c = a; c["XH_KEYS"] = "20:Enter"
    #expect(!BenchmarkLaunch.comparable(a, c))
    var d = a; d["XH_GPU_TEXTURE_MAX"] = "512"
    #expect(!BenchmarkLaunch.comparable(a, d))
}

// Both cases keep the same scene settings; only the upscaler's history policy changes.
@Test func spatialReplayChangesOnlyMetalFXHistoryPolicy() throws {
    let base = try baseline()
    let run = temp()
    let temporal = bench(.rtOff, run: run, base: base).overlay()
    let spatial = bench(.rtOffSpatial, run: run, base: base).overlay()
    #expect(temporal["XH_METALFX_SPATIAL"] == "0")
    #expect(spatial["XH_METALFX_SPATIAL"] == "1")
    #expect(temporal.filter { $0.key != "XH_METALFX_SPATIAL" }
        == spatial.filter { $0.key != "XH_METALFX_SPATIAL" })
    #expect(BenchmarkLaunch.comparable(temporal, spatial))
}
