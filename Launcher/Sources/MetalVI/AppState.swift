import Foundation
import SwiftUI
import AppKit

enum AppTab: String, CaseIterable, Identifiable {
    case play = "Play"
    case settings = "Settings"
    case collector = "Collect Data"
    case controls = "Controls"

    var id: String { rawValue }

    var icon: String {
        switch self {
        case .play: return "play.circle.fill"
        case .settings: return "slider.horizontal.3"
        case .collector: return "archivebox.fill"
        case .controls: return "gamecontroller.fill"
        }
    }
}

@MainActor
final class AppState: ObservableObject {
    @Published var config: LauncherConfig {
        didSet { config.save() }
    }
    @Published var selectedTab: AppTab = .play
    @Published var validationReport: RomValidationReport?
    @Published var isValidating: Bool = false
    @Published var showOnboarding: Bool = false

    // Art assets loaded from dump folder
    @Published var splashImage: NSImage?
    @Published var logoImage: NSImage?

    // Launch & Collector transient state
    @Published var statusBanner: StatusBanner?
    @Published var isLaunching: Bool = false
    @Published var runningGamePID: pid_t?
    @Published var showPostGameCollectPrompt: Bool = false

    @Published var discoveredSources: [DiscoveredRunSource] = []
    @Published var isCollecting: Bool = false
    @Published var collectorProgressText: String = ""
    @Published var generatedRunName: String = ""

    // Why the prebuilt hand-written kernels are left out on this Mac (nil: they load, or
    // they are switched off).
    @Published var kernelSetNote: String?

    // What the Play button shows while the game starts (nil: nothing is starting).
    @Published var launchStage: LaunchStage?

    // The shader warm-up task (nil: not running) and what it ended with.
    @Published var warmup: ShaderWarmupService.Progress?
    @Published var warmupSummary: WarmupSummary?
    @Published var showWarmupPrompt: Bool = false
    @Published var shaderState: ShaderStore.State = .notPrepared

    // MetalVI's data folder.
    @Published var dataFolderDisplay: String = MetalVIData.display(MetalVIData.rootURL)
    @Published var dataFolderIsDefault: Bool = MetalVIData.isDefault
    @Published var dataMoveText: String?

    private var gameWatchTimer: Timer?
    private var launchWatchTimer: Timer?

    /// How games are started (tests inject the process start).
    var launchRunner = LaunchRunner()
    /// The start in progress or running, with its own ID (nil: none).
    private var activeLaunch: (id: UUID, pid: pid_t)?
    /// A benchmark's timed stop, scheduled for `activeLaunch` only.
    private var benchmarkStop: DispatchWorkItem?
    private var warmupCancel: CancelFlag?
    private var warmupActivity: NSObjectProtocol?

    enum LaunchStage: Int, Comparable {
        case preparing
        case starting
        case opening
        case shown

        static func < (a: LaunchStage, b: LaunchStage) -> Bool { a.rawValue < b.rawValue }
    }

    struct WarmupSummary: Identifiable, Equatable {
        let id = UUID()
        let title: String
        let detail: String
        let isError: Bool
    }

    /// A stop request the warm-up's own thread reads.
    final class CancelFlag: @unchecked Sendable {
        private let lock = NSLock()
        private var value = false
        var isSet: Bool { lock.lock(); defer { lock.unlock() }; return value }
        func set() { lock.lock(); value = true; lock.unlock() }
    }

    struct StatusBanner: Identifiable, Equatable {
        let id = UUID()
        let title: String
        let detail: String
        let isError: Bool
    }

    init() {
        let firstStart = !FileManager.default.fileExists(atPath: LauncherConfig.configURL.path)
        var loaded = LauncherConfig.load()
        if firstStart {
            // A first start: the card suggested for this Mac's memory.
            let mode = PlayMode.recommendedForThisMac
            for (key, value) in mode.values { loaded.envValues[key] = value }
            loaded.playMode = mode
        } else if loaded.playMode == nil {
            // Settings from an earlier build: the card they already match, if any. Nothing
            // the user set is changed.
            loaded.playMode = PlayMode.matching(loaded.envValues)
        }
        self.config = loaded
        self.generatedRunName = GameLauncherService.generateRunName(config: loaded)

        if let folder = loaded.dumpFolderPath, !folder.isEmpty {
            validateFolder(folder, autoShowOnboardingIfInvalid: true)
        } else {
            showOnboarding = true
        }
        refreshShaderState()
        refreshKernelSetNote()
        if MetalVIData.chosenIsMissing, let chosen = MetalVIData.chosenURL {
            let path = MetalVIData.display(chosen)
            DispatchQueue.main.async { [weak self] in
                self?.showBanner(
                    "MetalVI's data folder is not there",
                    detail: "\(path) cannot be reached (is its disk connected?). Until it is back, MetalVI uses its default folder.",
                    isError: true
                )
            }
        }
    }

    var modifiedEnvCount: Int {
        EnvCatalog.all.filter { def in
            (config.envValues[def.key] ?? def.recommendedValue) != def.recommendedValue
        }.count
    }

    func envValue(for key: String) -> String {
        config.envValues[key] ?? EnvCatalog.byKey[key]?.recommendedValue ?? ""
    }

    func setEnvValue(_ value: String, for key: String) {
        config.envValues[key] = value
    }

    func isModified(_ key: String) -> Bool {
        guard let def = EnvCatalog.byKey[key] else { return false }
        return envValue(for: key) != def.recommendedValue
    }

    func resetEnv(_ key: String) {
        if let def = EnvCatalog.byKey[key] {
            config.envValues[key] = def.recommendedValue
        }
    }

    var activePresetName: String? {
        for preset in EnvCatalog.presets where preset.renderMode == config.renderMode {
            var expected = EnvCatalog.recommendedValues()
            for (k, v) in preset.overrides {
                expected[k] = v
            }
            let matchesAll = EnvCatalog.all.allSatisfy { def in
                let cur = config.envValues[def.key] ?? def.recommendedValue
                let exp = expected[def.key] ?? def.recommendedValue
                return cur == exp
            }
            if matchesAll {
                return preset.name
            }
        }
        return nil
    }

    func resetAllToRecommended() {
        config.envValues = EnvCatalog.recommendedValues()
        config.renderMode = .lit
        config.playMode = PlayMode.matching(config.envValues)
        showBanner("Applied Preset: M4 Air 16GB", detail: "Restored the M4 Air 16GB settings (44% render scale → MetalFX, Metal RT, world at real speed).", isError: false)
    }

    func applyPreset(_ preset: LauncherPreset) {
        var values = EnvCatalog.recommendedValues()
        for (k, v) in preset.overrides {
            values[k] = v
        }
        config.envValues = values
        config.renderMode = preset.renderMode
        showBanner("Applied Preset: \(preset.name)", detail: preset.subtitle, isError: false)
    }

    func pickDumpFolderWithPanel() {
        let panel = NSOpenPanel()
        panel.title = "Select GTA Scarlett Dump Folder"
        panel.message = "Choose the folder containing game_scarlett_master.exe and your .rpf game archives."
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        if let existing = config.dumpFolderPath {
            panel.directoryURL = URL(fileURLWithPath: existing)
        }
        if panel.runModal() == .OK, let url = panel.url {
            selectDumpFolder(url.path)
        }
    }

    func pickCustomBinaryWithPanel() {
        let panel = NSOpenPanel()
        panel.title = "Select xhost Binary"
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        if let folder = config.dumpFolderPath {
            panel.directoryURL = URL(fileURLWithPath: folder).appendingPathComponent("wt")
        }
        if panel.runModal() == .OK, let url = panel.url {
            config.xhostBinaryPath = url.path
            if let folder = config.dumpFolderPath {
                validateFolder(folder, autoShowOnboardingIfInvalid: false)
            }
        }
    }

    func selectDumpFolder(_ path: String) {
        config.dumpFolderPath = path
        validateFolder(path, autoShowOnboardingIfInvalid: false)
    }

    func validateFolder(_ path: String, autoShowOnboardingIfInvalid: Bool) {
        isValidating = true
        let customBin = config.xhostBinaryPath
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let report = RomValidator.validate(folderPath: path, customBinaryPath: customBin)
            let splash = report.splashImagePath.flatMap { NSImage(contentsOfFile: $0) }
            let logo = report.logoImagePath.flatMap { NSImage(contentsOfFile: $0) }
            let sources = DumpCollectorService.discoverSources(dumpFolderPath: path, lastRun: nil)

            DispatchQueue.main.async {
                guard let self else { return }
                self.validationReport = report
                self.splashImage = splash
                self.logoImage = logo
                self.isValidating = false
                let currentBin = self.config.xhostBinaryPath ?? ""
                let binExistsInDetected = report.detectedBinaries.contains(where: { $0.path == currentBin })
                if currentBin.isEmpty || (!binExistsInDetected && !FileManager.default.isExecutableFile(atPath: currentBin)) {
                    self.config.xhostBinaryPath = report.defaultBinaryPath
                }
                self.refreshDiscoveredSources()
                if autoShowOnboardingIfInvalid && !report.isPlayable {
                    self.showOnboarding = true
                }
                _ = sources
            }
        }
    }

    func refreshDiscoveredSources() {
        guard let folder = config.dumpFolderPath else { return }
        let last = config.lastRun
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let sources = DumpCollectorService.discoverSources(dumpFolderPath: folder, lastRun: last)
            DispatchQueue.main.async {
                self?.discoveredSources = sources
            }
        }
    }

    func regenerateRunName() {
        generatedRunName = GameLauncherService.generateRunName(config: config)
    }

    func cliPreview() -> String {
        if let plan = try? GameLauncherService.buildPlan(config: config, report: validationReport) {
            return plan.cliPreview
        }
        return "# Select a valid dump folder to preview launch command"
    }

    /// The runtime the game would be started with now (nil: no game folder yet).
    var runtimePath: String? {
        guard let folder = config.dumpFolderPath, !folder.isEmpty else { return nil }
        return GameLauncherService.runtimePath(
            config: config,
            report: validationReport,
            rootURL: URL(fileURLWithPath: folder, isDirectory: true)
        )
    }

    func refreshShaderState() {
        shaderState = ShaderStore.state(binaryPath: runtimePath)
    }

    /// The Play button: asks once about preparing shaders when they were never prepared
    /// for this runtime, else starts the game.
    func playTapped() {
        guard !isLaunching, warmup == nil, dataMoveText == nil else { return }
        refreshShaderState()
        let identity = runtimePath.map { ShaderStore.runtimeIdentity(binaryPath: $0) }
        let asked = identity != nil && config.warmupDeclinedFor == identity
        switch shaderState {
        case .prepared, .partly:
            launchGame()
        case .notPrepared, .otherRuntime:
            if asked || config.renderMode == .null {
                launchGame()
            } else {
                showWarmupPrompt = true
            }
        }
    }

    /// "Play without preparing": not asked again for this runtime build.
    func declineWarmupAndPlay() {
        showWarmupPrompt = false
        if let path = runtimePath {
            config.warmupDeclinedFor = ShaderStore.runtimeIdentity(binaryPath: path)
        }
        launchGame()
    }

    /// Starts the game. `benchmark`: a one-shot benchmark start whose settings go into that
    /// process only and are not kept; it stops itself after `benchmark.seconds`.
    func launchGame(benchmark: BenchmarkLaunch? = nil) {
        guard !isLaunching, warmup == nil, dataMoveText == nil else { return }
        if benchmark != nil, runningGamePID != nil { return }
        isLaunching = true
        launchStage = .preparing
        let cfg = config
        let rep = validationReport
        let runner = launchRunner
        // (Off the main thread: finding the Metal compiler and copying a first save take
        // a moment, and the window is to show what is going on meanwhile.)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            do {
                let (plan, pid) = try runner.start(config: cfg, report: rep, benchmark: benchmark)
                DispatchQueue.main.async {
                    self?.launchStage = .starting
                    self?.gameStarted(plan: plan, pid: pid, stopAfter: benchmark?.seconds)
                }
            } catch {
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.isLaunching = false
                    self.launchStage = nil
                    self.showBanner("Launch Failed", detail: error.localizedDescription, isError: true)
                }
            }
        }
    }

    private func gameStarted(plan: LaunchPlan, pid: pid_t, stopAfter: Int? = nil) {
        let launchID = UUID()
        activeLaunch = (launchID, pid)
        benchmarkStop?.cancel()
        benchmarkStop = nil
        if let stopAfter {
            let item = DispatchWorkItem { [weak self] in
                guard let self,
                      BenchmarkStop.shouldStop(scheduled: launchID, pid: pid, active: self.activeLaunch, running: self.runningGamePID)
                else { return }
                self.stopGame()
            }
            benchmarkStop = item
            DispatchQueue.main.asyncAfter(deadline: .now() + .seconds(stopAfter), execute: item)
        }
        let record = RunRecord(
            runName: plan.runName,
            startedAt: Date(),
            runDirectory: plan.runDirectory ?? (plan.workingDirectory + "/analysis/host"),
            logPath: plan.logPath,
            screenshotDir: plan.screenshotDir,
            renderMode: config.renderMode,
            binaryPath: plan.binaryPath
        )
        config.lastRun = record
        runningGamePID = pid
        generatedRunName = plan.runName

        // MetalVI stays until the game's window is on screen (its own log line says so), so
        // that the wait between the click and the window is not a blank one; a game that
        // stops before that is reported instead of MetalVI quietly going away.
        let started = Date()
        launchWatchTimer?.invalidate()
        launchWatchTimer = Timer.scheduledTimer(withTimeInterval: 0.4, repeats: true) { [weak self] timer in
            let alive = kill(pid, 0) == 0
            let sign = GameLauncherService.startSign(logPath: plan.logPath)
            let waited = Date().timeIntervalSince(started)
            Task { @MainActor [weak self] in
                guard let self, self.isLaunching, self.launchWatchTimer === timer else { return }
                if !alive {
                    timer.invalidate()
                    self.isLaunching = false
                    self.launchStage = nil
                    self.runningGamePID = nil
                    self.endLaunch(pid: pid)
                    let line = GameLauncherService.lastLogLine(logPath: plan.logPath)
                    self.showBanner(
                        "The game stopped right after starting",
                        detail: line.isEmpty ? "It left nothing in its log." : line,
                        isError: true
                    )
                    return
                }
                switch sign {
                case .nothingYet: break
                case .titleStarted: self.launchStage = max(self.launchStage ?? .starting, .opening)
                case .windowOpen: self.launchStage = .shown
                }
                if sign == .windowOpen || waited > 25 {
                    timer.invalidate()
                    DispatchQueue.main.asyncAfter(deadline: .now() + (sign == .windowOpen ? 0.9 : 0)) { [weak self] in
                        self?.finishLaunch(pid: pid)
                    }
                }
            }
        }
    }

    private func finishLaunch(pid: pid_t) {
        isLaunching = false
        launchStage = nil
        // The launcher stays open while the game runs, so that it can show "Running…" and
        // stop the game; it goes back to Play when the game ends.
        startWatchingGameExit(pid: pid, reopenOnExit: false)
    }

    // MARK: - Front page

    /// Applies one of the three ways to play. Only the variables the cards set are changed.
    func selectPlayMode(_ mode: PlayMode) {
        for (key, value) in mode.values {
            config.envValues[key] = value
        }
        config.renderMode = .lit
        config.playMode = mode
    }

    /// Asks Metal (off the main thread) whether it loads the direct-bind kernel folder a
    /// start would use; the launcher leaves a refused folder out (`GameLauncherService`).
    func refreshKernelSetNote() {
        guard envValue(for: "XH_USE_NATIVE_METALLIB") == "1" else {
            kernelSetNote = nil
            return
        }
        let folder = config.dumpFolderPath
        let directBindVal = envValue(for: "XH_GPU_DIRECT_BIND").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let directBindOn = !["", "0", "off", "false", "no"].contains(directBindVal)
        DispatchQueue.global(qos: .utility).async { [weak self] in
            var dir = BundledRuntime.inspect().nativeMetallibDirectDir
            if dir == nil, let folder {
                let ws = URL(fileURLWithPath: folder).appendingPathComponent("analysis/shaders/native-metallib-81-direct").path
                if FileManager.default.fileExists(atPath: ws) { dir = ws }
            }
            var reason = dir.flatMap { KernelSetProbe.refusal(folder: $0) }
            if let r = reason, directBindOn {
                reason = r + " Direct bind is turned off for the run, so the standard binding path draws instead."
            }
            DispatchQueue.main.async { self?.kernelSetNote = reason }
        }
    }

    /// True when the chosen card is the one suggested for this Mac's memory.
    var isAutoConfigured: Bool {
        config.playMode == PlayMode.recommendedForThisMac
    }

    /// True when the selected folder holds game_scarlett_master.exe.
    var gameFolderIsValid: Bool {
        guard let report = validationReport,
              let exe = report.items.first(where: { $0.id == "exe" }) else { return false }
        return exe.severity != .missing
    }

    var gameIsRunning: Bool { runningGamePID != nil }

    /// Why Play is refused for the render size (nil: the size has run in this mode).
    var renderSizeProblem: String? {
        GameLauncherService.renderSizeProblem(envValues: config.envValues)
    }

    /// Ends the running game: a polite request first, then a forced stop if it is still
    /// there after three seconds.
    func stopGame() {
        guard let pid = runningGamePID else { return }
        launchWatchTimer?.invalidate()
        isLaunching = false
        launchStage = nil
        kill(pid, SIGTERM)
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [weak self] in
            if kill(pid, 0) == 0 { kill(pid, SIGKILL) }
            guard let self, self.runningGamePID == pid else { return }
            self.gameWatchTimer?.invalidate()
            self.runningGamePID = nil
            self.endLaunch(pid: pid)
            self.refreshDiscoveredSources()
        }
    }

    /// The game started as `pid` has ended: its timed stop, if any, no longer applies.
    private func endLaunch(pid: pid_t) {
        guard activeLaunch?.pid == pid else { return }
        activeLaunch = nil
        benchmarkStop?.cancel()
        benchmarkStop = nil
    }

    /// Zips the latest run's logs, the launch settings and system details, with the home
    /// folder, the account name and the host name replaced by placeholders, and shows the
    /// zip in Finder.
    func exportDiagnosticReport() {
        guard let folder = config.dumpFolderPath, !folder.isEmpty else {
            showBanner("Choose the game folder first", detail: "The report is saved in the game folder's collected_runs folder.", isError: true)
            return
        }
        let last = config.lastRun
        let name = "diagnostics_" + GameLauncherService.generateRunName(config: config)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let source = DumpCollectorService.discoverSources(dumpFolderPath: folder, lastRun: last).first
            DispatchQueue.main.async {
                let options = CollectionOptions(
                    runName: name,
                    source: source,
                    includeLogs: true,
                    includeEnvAndRepro: true,
                    includeSystemInfo: true,
                    includeAISummary: true,
                    screenshotMode: .none,
                    maxSampledScreenshots: 0,
                    includeTelemetryAndCrashes: true,
                    notes: "Diagnostic report exported from the launcher."
                )
                self?.collectData(options: options, revealInFinder: true)
            }
        }
    }

    /// Moves everything in the launcher's shader cache folder to the Trash. The game
    /// compiles its shaders again as it meets them (or in a new warm-up pass).
    func resetShaderCache() {
        if gameIsRunning || isLaunching || warmup != nil {
            showBanner("The game is running", detail: "Close it before resetting the shader cache.", isError: true)
            return
        }
        let fm = FileManager.default
        let folder = MetalVIData.shaderCacheURL
        let items = (try? fm.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        var failed: [String] = []
        for item in items {
            do { try fm.trashItem(at: item, resultingItemURL: nil) } catch { failed.append(item.lastPathComponent) }
        }
        refreshShaderState()
        if failed.isEmpty {
            showBanner(
                "Shader cache reset",
                detail: items.isEmpty ? "It was already empty." : "\(items.count) item\(items.count == 1 ? "" : "s") moved to the Trash. Shaders compile again the next time they are needed.",
                isError: false
            )
        } else {
            showBanner("Some files were not removed", detail: failed.prefix(4).joined(separator: ", "), isError: true)
        }
    }

    // MARK: - Shader warm-up

    func startWarmup() {
        showWarmupPrompt = false
        guard warmup == nil, !isLaunching, dataMoveText == nil else { return }
        if let pid = runningGamePID, kill(pid, 0) == 0 {
            showBanner("The game is running", detail: "Close it before preparing shaders.", isError: true)
            return
        }
        let flag = CancelFlag()
        warmupCancel = flag
        warmupSummary = nil
        warmup = ShaderWarmupService.Progress(stage: .checking, fraction: 0, detail: "Checking the game and the runtime…")
        // (The Mac is kept awake: a pass put to sleep prepares nothing.)
        warmupActivity = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiated, .idleSystemSleepDisabled],
            reason: "Preparing the game's shaders"
        )
        let cfg = config
        let rep = validationReport
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let outcome = ShaderWarmupService.run(
                config: cfg,
                report: rep,
                isCancelled: { flag.isSet },
                progress: { p in DispatchQueue.main.async { if self?.warmupCancel === flag { self?.warmup = p } } }
            )
            DispatchQueue.main.async {
                guard let self else { return }
                self.warmup = nil
                self.warmupCancel = nil
                if let activity = self.warmupActivity {
                    ProcessInfo.processInfo.endActivity(activity)
                    self.warmupActivity = nil
                }
                self.refreshShaderState()
                self.warmupSummary = Self.summary(of: outcome)
            }
        }
    }

    func stopWarmup() {
        warmupCancel?.set()
        if var p = warmup {
            p.detail = "Stopping… what is prepared so far is kept."
            warmup = p
        }
    }

    private static func time(_ seconds: Int) -> String {
        seconds >= 90 ? "\(seconds / 60) min \(seconds % 60) s" : "\(seconds) s"
    }

    private static func summary(of outcome: ShaderWarmupService.Outcome) -> WarmupSummary {
        switch outcome {
        case .finished(let seconds, let pipelines, let passes):
            return WarmupSummary(
                title: "Shaders prepared",
                detail: "\(pipelines) shader pipelines made ready in \(time(seconds))\(passes > 1 ? " over \(passes) starts of the game (the earlier ones ended while compiling, which is expected on a first run)" : ""). The start of the game will not have to compile them while you play; places first seen later still compile theirs at first sight.",
                isError: false
            )
        case .stopped(let seconds, let pipelines):
            return WarmupSummary(
                title: "Stopped",
                detail: pipelines > 0
                    ? "\(pipelines) shader pipelines were made ready in \(time(seconds)) and are kept. You can prepare the rest later from Settings."
                    : "Nothing was prepared yet. You can run it later from Settings.",
                isError: false
            )
        case .endedEarly(let seconds, let pipelines, let passes, let lastLine):
            return WarmupSummary(
                title: "The pass ended early",
                detail: "The game stopped by itself in each of \(passes) start\(passes == 1 ? "" : "s") (\(time(seconds)) in all) with \(pipelines) shader pipelines ready (they are kept). Preparing again continues from there." + (lastLine.isEmpty ? "" : " The last ending: \(lastLine)"),
                isError: pipelines == 0
            )
        case .failed(let message):
            return WarmupSummary(title: "Shaders were not prepared", detail: message, isError: true)
        }
    }

    // MARK: - Data folder

    func pickDataFolderWithPanel() {
        let panel = NSOpenPanel()
        panel.title = "Choose Where MetalVI Keeps Its Data"
        panel.message = "Settings, saves and prepared shaders go into a MetalVI folder here."
        panel.prompt = "Use This Folder"
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.allowsMultipleSelection = false
        panel.directoryURL = MetalVIData.rootURL.deletingLastPathComponent()
        if panel.runModal() == .OK, let url = panel.url {
            moveData(to: MetalVIData.folder(forPicked: url))
        }
    }

    func resetDataFolderToDefault() {
        moveData(to: nil)
    }

    private func moveData(to target: URL?) {
        guard dataMoveText == nil, warmup == nil, !isLaunching else { return }
        if let pid = runningGamePID, kill(pid, 0) == 0 {
            showBanner("The game is running", detail: "Close it before moving MetalVI's data.", isError: true)
            return
        }
        config.save()
        dataMoveText = "Preparing…"
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let result = Result { try MetalVIData.move(to: target) { text in DispatchQueue.main.async { self?.dataMoveText = text } } }
            DispatchQueue.main.async {
                guard let self else { return }
                self.dataMoveText = nil
                switch result {
                case .success(let moved):
                    // (The settings of the folder now in use: the copy just made, or the
                    // ones that folder already held.)
                    self.config = LauncherConfig.load()
                    self.dataFolderDisplay = MetalVIData.display(MetalVIData.rootURL)
                    self.dataFolderIsDefault = MetalVIData.isDefault
                    self.refreshShaderState()
                    var parts: [String] = []
                    if moved.adoptedExisting { parts.append("The MetalVI data already in that folder is used.") }
                    if moved.copiedSaves { parts.append("Saves and settings were copied; the old folder keeps its copy.") }
                    if moved.movedShaders { parts.append("Prepared shaders were moved.") }
                    parts.append(contentsOf: moved.notes)
                    self.showBanner("MetalVI data is now in \(self.dataFolderDisplay)", detail: parts.joined(separator: " "), isError: false)
                case .failure(let error):
                    self.showBanner("The data folder was not changed", detail: error.localizedDescription, isError: true)
                }
            }
        }
    }

    private func startWatchingGameExit(pid: pid_t, reopenOnExit: Bool) {
        gameWatchTimer?.invalidate()
        gameWatchTimer = Timer.scheduledTimer(withTimeInterval: 1.5, repeats: true) { [weak self] timer in
            let alive = kill(pid, 0) == 0
            if !alive {
                timer.invalidate()
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.runningGamePID = nil
                    self.endLaunch(pid: pid)
                    self.refreshDiscoveredSources()
                    if reopenOnExit {
                        NSApp.unhide(nil)
                        NSApp.activate(ignoringOtherApps: true)
                        self.showPostGameCollectPrompt = true
                    }
                }
            }
        }
    }

    func collectData(options: CollectionOptions, revealInFinder: Bool = false) {
        guard !isCollecting else { return }
        isCollecting = true
        collectorProgressText = "Preparing run bundle..."
        let cfg = config
        let rep = validationReport

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            do {
                let record = try DumpCollectorService.collectAndZip(config: cfg, report: rep, options: options) { status in
                    DispatchQueue.main.async {
                        self?.collectorProgressText = status
                    }
                }
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.isCollecting = false
                    self.collectorProgressText = ""
                    self.config.collectedZips.insert(record, at: 0)
                    if self.config.collectedZips.count > 25 {
                        self.config.collectedZips = Array(self.config.collectedZips.prefix(25))
                    }
                    self.regenerateRunName()
                    if revealInFinder {
                        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: record.zipPath)])
                    }
                    self.showBanner(
                        "Collected \(record.runName).zip",
                        detail: "\(ByteCountFormatter.string(fromByteCount: record.sizeBytes, countStyle: .file)) • \(record.includedFilesCount) items ready to send to the developer.",
                        isError: false
                    )
                }
            } catch {
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.isCollecting = false
                    self.collectorProgressText = ""
                    self.showBanner("Collection Failed", detail: error.localizedDescription, isError: true)
                }
            }
        }
    }

    func quickCollectLatest() {
        refreshDiscoveredSources()
        let source = discoveredSources.first
        let name = generatedRunName.isEmpty ? GameLauncherService.generateRunName(config: config) : generatedRunName
        let opts = CollectionOptions(
            runName: name,
            source: source,
            includeLogs: true,
            includeEnvAndRepro: true,
            includeSystemInfo: true,
            includeAISummary: true,
            screenshotMode: .aiOptimized,
            maxSampledScreenshots: 12,
            includeTelemetryAndCrashes: true,
            notes: "Quick-collected from Play Hub."
        )
        collectData(options: opts)
    }

    func showBanner(_ title: String, detail: String, isError: Bool) {
        let banner = StatusBanner(title: title, detail: detail, isError: isError)
        statusBanner = banner
        DispatchQueue.main.asyncAfter(deadline: .now() + 6.0) { [weak self] in
            if self?.statusBanner?.id == banner.id {
                withAnimation(.easeOut(duration: 0.25)) {
                    self?.statusBanner = nil
                }
            }
        }
    }
}
