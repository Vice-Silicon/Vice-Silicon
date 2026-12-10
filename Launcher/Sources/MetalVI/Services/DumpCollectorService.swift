import Foundation
import AppKit

enum ScreenshotCollectionMode: String, CaseIterable, Identifiable {
    case aiOptimized = "Compact (Sampled JPG + Contact Sheet)"
    case rawAll = "Raw Original BMP/PNG Files"
    case none = "Skip Screenshots (Logs Only)"

    var id: String { rawValue }
}

struct DiscoveredRunSource: Identifiable, Hashable {
    let id: String
    let label: String
    let subtitle: String
    let modifiedAt: Date
    let logPath: String?
    let envPath: String?
    let screenshotDir: String?
    let sidecarPaths: [String]
}

struct CollectionOptions {
    var runName: String
    var source: DiscoveredRunSource?
    var includeLogs: Bool = true
    var includeEnvAndRepro: Bool = true
    var includeSystemInfo: Bool = true
    var includeAISummary: Bool = true
    var screenshotMode: ScreenshotCollectionMode = .aiOptimized
    var maxSampledScreenshots: Int = 12
    var includeTelemetryAndCrashes: Bool = true
    var notes: String = ""
}

enum CollectorError: LocalizedError {
    case invalidDumpFolder
    case zipFailed(String)

    var errorDescription: String? {
        switch self {
        case .invalidDumpFolder:
            return "Select a valid game dump folder before collecting data."
        case .zipFailed(let reason):
            return "Failed to create zip archive: \(reason)"
        }
    }
}

enum DumpCollectorService {
    static func discoverSources(dumpFolderPath: String, lastRun: RunRecord?) -> [DiscoveredRunSource] {
        let fm = FileManager.default
        let root = URL(fileURLWithPath: dumpFolderPath, isDirectory: true)
        let hostDir = root.appendingPathComponent("analysis/host", isDirectory: true)
        var sources: [DiscoveredRunSource] = []

        let userLog = hostDir.appendingPathComponent("user_run.log")

        // 1. Latest Launcher Run (only if recorded to its own run directory, not duplicating user_run.log)
        if let last = lastRun, last.logPath != userLog.path, fm.fileExists(atPath: last.logPath) {
            let runDirURL = URL(fileURLWithPath: last.runDirectory, isDirectory: true)
            let envFile = runDirURL.appendingPathComponent("run.env").path
            sources.append(DiscoveredRunSource(
                id: "last_launcher:\(last.runName)",
                label: "Latest MetalVI Run (\(last.runName))",
                subtitle: "Recorded via MetalVI",
                modifiedAt: last.startedAt,
                logPath: last.logPath,
                envPath: fm.fileExists(atPath: envFile) ? envFile : nil,
                screenshotDir: last.screenshotDir,
                sidecarPaths: []
            ))
        }

        // 2. Default user_run.log (from play.sh or non-recording launch)
        if fm.fileExists(atPath: userLog.path) {
            let mod = (try? fm.attributesOfItem(atPath: userLog.path)[.modificationDate] as? Date) ?? .distantPast
            let sz = (try? fm.attributesOfItem(atPath: userLog.path)[.size] as? NSNumber)?.int64Value ?? 0
            let prevLog = hostDir.appendingPathComponent("user_run.prev.log").path
            let unimpl = hostDir.appendingPathComponent("unimplemented_all.txt").path
            var sidecars: [String] = []
            if fm.fileExists(atPath: unimpl) { sidecars.append(unimpl) }
            if fm.fileExists(atPath: prevLog) { sidecars.append(prevLog) }
            sources.append(DiscoveredRunSource(
                id: "user_run_log",
                label: "Current Session (user_run.log)",
                subtitle: "Standard play.sh / Launcher output • \(ByteCountFormatter.string(fromByteCount: sz, countStyle: .file))",
                modifiedAt: mod,
                logPath: userLog.path,
                envPath: nil,
                screenshotDir: nil,
                sidecarPaths: sidecars
            ))
        }

        // 3. Recorded launcher_runs folders
        let launcherRunsDir = hostDir.appendingPathComponent("launcher_runs", isDirectory: true)
        if let entries = try? fm.contentsOfDirectory(atPath: launcherRunsDir.path) {
            for name in entries where !name.hasPrefix(".") {
                if let last = lastRun, last.runName == name { continue }
                let dir = launcherRunsDir.appendingPathComponent(name, isDirectory: true)
                let log = dir.appendingPathComponent("run.log").path
                let env = dir.appendingPathComponent("run.env").path
                let shots = dir.appendingPathComponent("screenshots").path
                guard fm.fileExists(atPath: log) else { continue }
                let mod = (try? fm.attributesOfItem(atPath: log)[.modificationDate] as? Date) ?? .distantPast
                sources.append(DiscoveredRunSource(
                    id: "launcher_run:\(name)",
                    label: "Launcher Run: \(name)",
                    subtitle: "Saved in analysis/host/launcher_runs",
                    modifiedAt: mod,
                    logPath: log,
                    envPath: fm.fileExists(atPath: env) ? env : nil,
                    screenshotDir: fm.fileExists(atPath: shots) ? shots : nil,
                    sidecarPaths: []
                ))
            }
        }

        // 4. Recent draw_run test runs (top 12 by mtime)
        let drawRunDir = hostDir.appendingPathComponent("draw_run", isDirectory: true)
        if let entries = try? fm.contentsOfDirectory(atPath: drawRunDir.path) {
            let logFiles = entries.filter { $0.hasSuffix(".log") && !$0.hasPrefix(".") }
            var drawSources: [DiscoveredRunSource] = []
            for lf in logFiles {
                let base = String(lf.dropLast(4))
                let logURL = drawRunDir.appendingPathComponent(lf)
                let mod = (try? fm.attributesOfItem(atPath: logURL.path)[.modificationDate] as? Date) ?? .distantPast
                let envURL = drawRunDir.appendingPathComponent("\(base).env")
                let shotDirURL = drawRunDir.appendingPathComponent(base, isDirectory: true)
                var isDir: ObjCBool = false
                let hasShotDir = fm.fileExists(atPath: shotDirURL.path, isDirectory: &isDir) && isDir.boolValue

                var sidecars: [String] = []
                for ext in [".footprint.txt", ".wired.txt", ".others"] {
                    let p = drawRunDir.appendingPathComponent("\(base)\(ext)").path
                    if fm.fileExists(atPath: p) { sidecars.append(p) }
                }

                drawSources.append(DiscoveredRunSource(
                    id: "draw_run:\(base)",
                    label: "draw_run: \(base)",
                    subtitle: hasShotDir ? "Log + Env + Screenshot frames + Telemetry" : "Log + Telemetry",
                    modifiedAt: mod,
                    logPath: logURL.path,
                    envPath: fm.fileExists(atPath: envURL.path) ? envURL.path : nil,
                    screenshotDir: hasShotDir ? shotDirURL.path : nil,
                    sidecarPaths: sidecars
                ))
            }
            drawSources.sort { $0.modifiedAt > $1.modifiedAt }
            sources.append(contentsOf: drawSources.prefix(12))
        }

        return sources
    }

    /// Redacts personal/machine identifiers (home path, volume name, hostname, domain, OS user)
    /// from diagnostic logs, scripts, and crash reports before zipping.
    private static func redactIdentifiers(_ raw: String, rootPath: String) -> String {
        var text = raw
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        if !home.isEmpty && home != "/" {
            text = text.replacingOccurrences(of: home, with: "/Users/user")
        }
        if rootPath.hasPrefix("/Volumes/") {
            let comps = rootPath.split(separator: "/", omittingEmptySubsequences: true)
            if comps.count >= 2 {
                let volPrefix = "/Volumes/\(comps[1])"
                text = text.replacingOccurrences(of: volPrefix, with: "/Volumes/GameDrive")
            }
        }
        var hostTokens: Set<String> = []
        let fullHost = ProcessInfo.processInfo.hostName
        if !fullHost.isEmpty {
            hostTokens.insert(fullHost)
            let parts = fullHost.split(separator: ".").map(String.init)
            if let first = parts.first, first.count >= 4 {
                hostTokens.insert(first)
            }
            if parts.count >= 2 {
                let domain = parts.dropFirst().joined(separator: ".")
                if domain.count >= 4 && domain.lowercased() != "local" {
                    hostTokens.insert(domain)
                }
                for p in parts.dropFirst() where p.count >= 4 && p.lowercased() != "local" {
                    hostTokens.insert(p)
                }
            }
        }
        for tok in hostTokens.sorted(by: { $0.count > $1.count }) {
            text = text.replacingOccurrences(of: tok, with: "mac-host", options: .caseInsensitive)
        }
        let user = NSUserName()
        if user.count >= 3 {
            text = text.replacingOccurrences(of: "\(user)@", with: "user@", options: .caseInsensitive)
            // The account name on its own (a path outside the home folder, a log line),
            // as a whole word only so that longer words that contain it stay as they are.
            text = text.replacingOccurrences(
                of: "(?<![A-Za-z0-9_.-])" + NSRegularExpression.escapedPattern(for: user) + "(?![A-Za-z0-9_-])",
                with: "user",
                options: .regularExpression
            )
        }
        // Redact any GitHub owner handle configured in local git remotes
        let gitCfgPath = URL(fileURLWithPath: rootPath).appendingPathComponent("MetalVI/.git/config").path
        if let gitCfg = try? String(contentsOfFile: gitCfgPath, encoding: .utf8),
           let rx = try? NSRegularExpression(pattern: "github\\.com[:/]([A-Za-z0-9_.-]+)", options: [.caseInsensitive]) {
            let ns = gitCfg as NSString
            for m in rx.matches(in: gitCfg, range: NSRange(location: 0, length: ns.length)) where m.numberOfRanges > 1 {
                let owner = ns.substring(with: m.range(at: 1))
                if owner.count >= 4 {
                    text = text.replacingOccurrences(of: owner, with: "github-user", options: .caseInsensitive)
                }
            }
        }
        return text
    }

    static func collectAndZip(
        config: LauncherConfig,
        report: RomValidationReport?,
        options: CollectionOptions,
        progress: @escaping @Sendable (String) -> Void
    ) throws -> CollectedZipRecord {
        guard let rootPath = config.dumpFolderPath, !rootPath.isEmpty else {
            throw CollectorError.invalidDumpFolder
        }
        let fm = FileManager.default
        let rootURL = URL(fileURLWithPath: rootPath, isDirectory: true)
        let outputDir = rootURL.appendingPathComponent("collected_runs", isDirectory: true)
        try fm.createDirectory(at: outputDir, withIntermediateDirectories: true)

        let cleanName = sanitizeFileName(options.runName.isEmpty ? GameLauncherService.generateRunName(config: config) : options.runName)
        let stagingBase = fm.temporaryDirectory.appendingPathComponent("gta-collector-\(UUID().uuidString)", isDirectory: true)
        let bundleDir = stagingBase.appendingPathComponent(cleanName, isDirectory: true)
        try fm.createDirectory(at: bundleDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: stagingBase) }

        var includedFiles: [String] = []
        var logDigest = LogDigest()

        // 1. Environment & Repro script
        if options.includeEnvAndRepro {
            progress("Saving environment & reproduction script...")
            if let srcEnv = options.source?.envPath, fm.fileExists(atPath: srcEnv),
               let srcText = try? String(contentsOfFile: srcEnv, encoding: .utf8) {
                let dst = bundleDir.appendingPathComponent("source_run.env")
                try? redactIdentifiers(srcText, rootPath: rootPath).write(to: dst, atomically: true, encoding: .utf8)
                includedFiles.append("source_run.env")
            }
            if let plan = try? GameLauncherService.buildPlan(config: config, report: report, runNameOverride: cleanName) {
                let envText = redactIdentifiers(
                    plan.environment.keys.sorted().map { "\($0)=\(plan.environment[$0] ?? "")" }.joined(separator: "\n") + "\n",
                    rootPath: rootPath
                )
                try? envText.write(to: bundleDir.appendingPathComponent("launcher_config.env"), atomically: true, encoding: .utf8)
                includedFiles.append("launcher_config.env")

                let repro = redactIdentifiers(
                    "#!/bin/sh\n# Auto-generated reproduction script for \(cleanName)\nset -e\ncd \"\(plan.workingDirectory)\"\n\(plan.cliPreview)\n",
                    rootPath: rootPath
                )
                let reproURL = bundleDir.appendingPathComponent("reproduce.sh")
                try? repro.write(to: reproURL, atomically: true, encoding: .utf8)
                try? fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: reproURL.path)
                includedFiles.append("reproduce.sh")
            }
        }

        // 2. Logs + Smart AI Extracts
        if options.includeLogs, let logPath = options.source?.logPath, fm.fileExists(atPath: logPath) {
            progress("Analyzing & packaging run logs...")
            let logURL = URL(fileURLWithPath: logPath)
            let attrs = try? fm.attributesOfItem(atPath: logPath)
            let logBytes = (attrs?[.size] as? NSNumber)?.int64Value ?? 0

            if let rawText = try? String(contentsOf: logURL, encoding: .utf8) {
                let text = redactIdentifiers(rawText, rootPath: rootPath)
                if logBytes <= 40 * 1024 * 1024 {
                    let dst = bundleDir.appendingPathComponent("run.log")
                    try? text.write(to: dst, atomically: true, encoding: .utf8)
                    includedFiles.append("run.log (\(ByteCountFormatter.string(fromByteCount: logBytes, countStyle: .file)))")
                }
                logDigest = analyzeLog(text)
                let lines = text.components(separatedBy: .newlines)
                let tailLines = lines.suffix(500).joined(separator: "\n")
                try? tailLines.write(to: bundleDir.appendingPathComponent("log_tail_500.txt"), atomically: true, encoding: .utf8)
                includedFiles.append("log_tail_500.txt")

                if !logDigest.interestingLines.isEmpty {
                    let errs = logDigest.interestingLines.joined(separator: "\n") + "\n"
                    try? errs.write(to: bundleDir.appendingPathComponent("log_highlights.txt"), atomically: true, encoding: .utf8)
                    includedFiles.append("log_highlights.txt")
                }

                if logBytes > 40 * 1024 * 1024 {
                    let headTail = (lines.prefix(2000) + ["\n... [TRUNCATED MIDDLE OF LARGE LOG] ...\n"] + lines.suffix(4000)).joined(separator: "\n")
                    try? headTail.write(to: bundleDir.appendingPathComponent("run_excerpt.log"), atomically: true, encoding: .utf8)
                    includedFiles.append("run_excerpt.log")
                }
            }
        }

        // 3. System, Metal & Git info
        let sysInfo = redactIdentifiers(
            collectSystemInfo(rootURL: rootURL, binaryPath: config.xhostBinaryPath ?? report?.defaultBinaryPath),
            rootPath: rootPath
        )
        if options.includeSystemInfo {
            progress("Capturing macOS, Apple Silicon & git info...")
            try? sysInfo.write(to: bundleDir.appendingPathComponent("system_info.txt"), atomically: true, encoding: .utf8)
            includedFiles.append("system_info.txt")
        }

        // 4. Screenshots (AI-Optimized Sampled JPG + Contact Sheet OR Raw)
        if options.screenshotMode != .none, let shotDir = options.source?.screenshotDir, fm.fileExists(atPath: shotDir) {
            let shotURL = URL(fileURLWithPath: shotDir, isDirectory: true)
            let allImages = (try? fm.contentsOfDirectory(at: shotURL, includingPropertiesForKeys: nil))?
                .filter { ["bmp", "png", "jpg", "jpeg"].contains($0.pathExtension.lowercased()) }
                .sorted { $0.lastPathComponent < $1.lastPathComponent } ?? []

            if !allImages.isEmpty {
                let dstShots = bundleDir.appendingPathComponent("screenshots", isDirectory: true)
                try? fm.createDirectory(at: dstShots, withIntermediateDirectories: true)

                switch options.screenshotMode {
                case .aiOptimized:
                    progress("Compressing sampled screenshots & building contact sheet...")
                    let sampled = sampleEvenly(allImages, maxCount: max(2, options.maxSampledScreenshots))
                    var loadedForSheet: [(String, NSImage)] = []
                    for imgURL in sampled {
                        if let img = NSImage(contentsOf: imgURL),
                           let jpegData = encodeJPEG(image: img, maxWidth: 1280, quality: 0.80) {
                            let baseName = imgURL.deletingPathExtension().lastPathComponent + ".jpg"
                            let outURL = dstShots.appendingPathComponent(baseName)
                            try? jpegData.write(to: outURL)
                            includedFiles.append("screenshots/\(baseName)")
                            loadedForSheet.append((imgURL.deletingPathExtension().lastPathComponent, img))
                        }
                    }
                    if let sheetData = buildContactSheet(frames: loadedForSheet) {
                        let sheetURL = bundleDir.appendingPathComponent("contact_sheet.jpg")
                        try? sheetData.write(to: sheetURL)
                        includedFiles.append("contact_sheet.jpg (\(loadedForSheet.count) frames)")
                    }
                case .rawAll:
                    progress("Copying \(allImages.count) raw screenshot files...")
                    for imgURL in allImages {
                        let outURL = dstShots.appendingPathComponent(imgURL.lastPathComponent)
                        try? fm.copyItem(at: imgURL, to: outURL)
                    }
                    includedFiles.append("screenshots/ (\(allImages.count) raw files)")
                case .none:
                    break
                }
            }
        }

        // 5. Telemetry sidecars & recent xhost crash reports
        if options.includeTelemetryAndCrashes {
            progress("Gathering telemetry & crash diagnostics...")
            let diagDir = bundleDir.appendingPathComponent("telemetry", isDirectory: true)
            var diagAdded = false

            for p in (options.source?.sidecarPaths ?? []) where fm.fileExists(atPath: p) {
                if !diagAdded {
                    try? fm.createDirectory(at: diagDir, withIntermediateDirectories: true)
                    diagAdded = true
                }
                let name = URL(fileURLWithPath: p).lastPathComponent
                try? fm.copyItem(atPath: p, toPath: diagDir.appendingPathComponent(name).path)
                includedFiles.append("telemetry/\(name)")
            }

            // Recent xhost crash reports from ~/Library/Logs/DiagnosticReports (last 24h)
            let crashRoot = fm.homeDirectoryForCurrentUser.appendingPathComponent("Library/Logs/DiagnosticReports")
            if let crashEntries = try? fm.contentsOfDirectory(at: crashRoot, includingPropertiesForKeys: [.contentModificationDateKey]) {
                let cutoff = Date().addingTimeInterval(-86400)
                let matching = crashEntries.filter { url in
                    let n = url.lastPathComponent.lowercased()
                    guard n.contains("xhost") else { return false }
                    let mod = (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
                    return mod > cutoff
                }.sorted { $0.lastPathComponent > $1.lastPathComponent }.prefix(3)

                for crashURL in matching {
                    if !diagAdded {
                        try? fm.createDirectory(at: diagDir, withIntermediateDirectories: true)
                        diagAdded = true
                    }
                    let dst = diagDir.appendingPathComponent(crashURL.lastPathComponent)
                    if let crashText = try? String(contentsOf: crashURL, encoding: .utf8) {
                        try? redactIdentifiers(crashText, rootPath: rootPath).write(to: dst, atomically: true, encoding: .utf8)
                    } else {
                        try? fm.copyItem(at: crashURL, to: dst)
                    }
                    includedFiles.append("telemetry/\(crashURL.lastPathComponent)")
                }
            }
        }

        // 6. RUN_SUMMARY.md
        if options.includeAISummary {
            progress("Generating RUN_SUMMARY.md...")
            let summary = redactIdentifiers(
                buildAISummaryMarkdown(
                    runName: cleanName,
                    config: config,
                    report: report,
                    options: options,
                    sysInfo: sysInfo,
                    logDigest: logDigest,
                    includedFiles: includedFiles
                ),
                rootPath: rootPath
            )
            try? summary.write(to: bundleDir.appendingPathComponent("RUN_SUMMARY.md"), atomically: true, encoding: .utf8)
            includedFiles.insert("RUN_SUMMARY.md", at: 0)
        }

        // 7. Create zip with ditto
        progress("Creating zip archive...")
        let zipURL = outputDir.appendingPathComponent("\(cleanName).zip")
        if fm.fileExists(atPath: zipURL.path) {
            try? fm.removeItem(at: zipURL)
        }

        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
        proc.arguments = ["-c", "-k", "--sequesterRsrc", "--keepParent", bundleDir.path, zipURL.path]
        let errPipe = Pipe()
        proc.standardError = errPipe
        try proc.run()
        proc.waitUntilExit()

        guard proc.terminationStatus == 0 else {
            let errText = String(data: errPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? "Unknown ditto error"
            throw CollectorError.zipFailed(errText)
        }

        let zipSize = (try? fm.attributesOfItem(atPath: zipURL.path)[.size] as? NSNumber)?.int64Value ?? 0
        progress("Done! Created \(cleanName).zip")

        return CollectedZipRecord(
            runName: cleanName,
            zipPath: zipURL.path,
            createdAt: Date(),
            sizeBytes: zipSize,
            includedFilesCount: includedFiles.count
        )
    }

    private struct LogDigest {
        var totalLines: Int = 0
        var warningCount: Int = 0
        var errorCount: Int = 0
        var statsLines: [String] = []
        var gpuTimeLines: [String] = []
        var interestingLines: [String] = []
    }

    private static func analyzeLog(_ text: String) -> LogDigest {
        var digest = LogDigest()
        let lines = text.components(separatedBy: .newlines)
        digest.totalLines = lines.count

        for line in lines {
            let lower = line.lowercased()
            if lower.contains("stats at") {
                digest.statsLines.append(line)
            }
            if lower.contains("gpu time by pass") || lower.contains("pass_times") {
                digest.gpuTimeLines.append(line)
            }
            if lower.contains("error") || lower.contains("fault") || lower.contains("panic") || lower.contains("assert") {
                digest.errorCount += 1
                if digest.interestingLines.count < 200 {
                    digest.interestingLines.append(line)
                }
            } else if lower.contains("warn") {
                digest.warningCount += 1
                if digest.interestingLines.count < 200 {
                    digest.interestingLines.append(line)
                }
            }
        }
        return digest
    }

    private static func collectSystemInfo(rootURL: URL, binaryPath: String?) -> String {
        func runTool(_ path: String, _ args: [String], cwd: URL? = nil) -> String {
            let p = Process()
            p.executableURL = URL(fileURLWithPath: path)
            p.arguments = args
            if let cwd { p.currentDirectoryURL = cwd }
            let pipe = Pipe()
            p.standardOutput = pipe
            p.standardError = Pipe()
            do {
                try p.run()
                p.waitUntilExit()
                return String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8)?
                    .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            } catch {
                return ""
            }
        }

        let macOSVer = runTool("/usr/bin/sw_vers", [])
        let cpuBrand = runTool("/usr/sbin/sysctl", ["-n", "machdep.cpu.brand_string"])
        let hwModel = runTool("/usr/sbin/sysctl", ["-n", "hw.model"])
        let memBytes = Int64(runTool("/usr/sbin/sysctl", ["-n", "hw.memsize"])) ?? 0
        let memFormatted = ByteCountFormatter.string(fromByteCount: memBytes, countStyle: .memory)

        let nativeWT = rootURL.appendingPathComponent("wt/native")
        let gitBranch = runTool("/usr/bin/git", ["rev-parse", "--abbrev-ref", "HEAD"], cwd: nativeWT)
        let gitCommit = runTool("/usr/bin/git", ["log", "-1", "--oneline"], cwd: nativeWT)

        var binInfo = "Not set"
        if let bp = binaryPath, let attrs = try? FileManager.default.attributesOfItem(atPath: bp) {
            let mod = (attrs[.modificationDate] as? Date)?.formatted(date: .abbreviated, time: .standard) ?? "?"
            let sz = (attrs[.size] as? NSNumber)?.int64Value ?? 0
            binInfo = "\(bp)\n  Size: \(ByteCountFormatter.string(fromByteCount: sz, countStyle: .file)) | Modified: \(mod)"
        }

        return """
        === System & Build Snapshot ===
        Date: \(ISO8601DateFormatter().string(from: Date()))
        Model: \(hwModel)
        CPU/SoC: \(cpuBrand)
        Memory: \(memFormatted)

        --- macOS ---
        \(macOSVer)

        --- Native Worktree Git ---
        Branch: \(gitBranch.isEmpty ? "n/a" : gitBranch)
        HEAD: \(gitCommit.isEmpty ? "n/a" : gitCommit)

        --- Active xhost Binary ---
        \(binInfo)
        """
    }

    private static func buildAISummaryMarkdown(
        runName: String,
        config: LauncherConfig,
        report: RomValidationReport?,
        options: CollectionOptions,
        sysInfo: String,
        logDigest: LogDigest,
        includedFiles: [String]
    ) -> String {
        let modifiedVars = EnvCatalog.all.compactMap { def -> String? in
            let current = config.envValues[def.key] ?? def.recommendedValue
            guard current != def.recommendedValue else { return nil }
            return "- `\(def.key)`: `\(current.isEmpty ? "(unset)" : current)` (recommended: `\(def.recommendedValue.isEmpty ? "(unset)" : def.recommendedValue)`)"
        }

        let notesSection = options.notes.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? "_None provided._"
            : options.notes

        let statsSample = logDigest.statsLines.suffix(10).joined(separator: "\n")
        let gpuSample = logDigest.gpuTimeLines.suffix(6).joined(separator: "\n")

        return """
        # Run Dump Bundle: `\(runName)`

        - **Collected:** \(ISO8601DateFormatter().string(from: Date()))
        - **Title:** \(report?.gameTitle ?? "Grand Theft Auto VI") (\(report?.gameVersion ?? "Scarlett"))
        - **Source:** \(options.source?.label ?? "Manual")
        - **Render Mode:** `\(config.renderMode.rawValue)`
        - **Screen Resolution:** `\((config.envValues["XH_TITLE_OUTPUT"] ?? "").isEmpty ? "1920x1080" : config.envValues["XH_TITLE_OUTPUT"]!)` | **Window Mode:** `\(config.envValues["XH_WINDOW_MODE"] ?? "window")`
        - **Texture Max:** `\(config.envValues["XH_GPU_TEXTURE_MAX"] ?? "256")` | **Metal RT:** `\(config.envValues["XH_GPU_RT"] ?? "metal")` | **Upscaler:** `\(config.envValues["XH_GPU_UPSCALER"] ?? "metalfx")` | **Frame Gen:** `\(config.envValues["XH_GPU_FRAMEGEN"] ?? "off")`

        ## User Notes
        \(notesSection)

        ## Settings Diff vs Recommended (`play.sh`)
        \(modifiedVars.isEmpty ? "_All catalog variables match recommended defaults._" : modifiedVars.joined(separator: "\n"))

        ## Shader Warm-up
        \(ShaderStore.summaryLines(binaryPath: config.dumpFolderPath.map { GameLauncherService.runtimePath(config: config, report: report, rootURL: URL(fileURLWithPath: $0, isDirectory: true)) }).joined(separator: "\n"))

        ## Log Overview
        - Total lines: **\(logDigest.totalLines)**
        - Error / fault / panic mentions: **\(logDigest.errorCount)**
        - Warning mentions: **\(logDigest.warningCount)**

        \(statsSample.isEmpty ? "" : "### Latest Stats Lines\n```text\n\(statsSample)\n```\n")
        \(gpuSample.isEmpty ? "" : "### GPU Pass Times\n```text\n\(gpuSample)\n```\n")

        ## System & Build
        ```text
        \(sysInfo)
        ```

        ## Files Included in This Zip
        \(includedFiles.map { "- `\($0)`" }.joined(separator: "\n"))
        """
    }

    private static func sampleEvenly<T>(_ items: [T], maxCount: Int) -> [T] {
        guard items.count > maxCount, maxCount >= 2 else { return items }
        var result: [T] = []
        let lastIdx = items.count - 1
        for i in 0..<maxCount {
            let idx = Int(round(Double(i) * Double(lastIdx) / Double(maxCount - 1)))
            result.append(items[idx])
        }
        return result
    }

    private static func encodeJPEG(image: NSImage, maxWidth: CGFloat, quality: CGFloat) -> Data? {
        guard let cgImg = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else { return nil }
        let origW = CGFloat(cgImg.width)
        let origH = CGFloat(cgImg.height)
        let scale = origW > maxWidth ? (maxWidth / origW) : 1.0
        let targetW = max(1, Int(origW * scale))
        let targetH = max(1, Int(origH * scale))

        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: targetW,
            pixelsHigh: targetH,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else { return nil }

        NSGraphicsContext.saveGraphicsState()
        if let ctx = NSGraphicsContext(bitmapImageRep: rep) {
            NSGraphicsContext.current = ctx
            ctx.imageInterpolation = .high
            NSImage(cgImage: cgImg, size: NSSize(width: targetW, height: targetH))
                .draw(in: NSRect(x: 0, y: 0, width: targetW, height: targetH))
        }
        NSGraphicsContext.restoreGraphicsState()

        return rep.representation(using: .jpeg, properties: [.compressionFactor: quality])
    }

    private static func buildContactSheet(frames: [(String, NSImage)]) -> Data? {
        guard !frames.isEmpty else { return nil }
        let cols = min(3, frames.count)
        let rows = Int(ceil(Double(frames.count) / Double(cols)))
        let tileW: CGFloat = 480
        let tileH: CGFloat = 270
        let pad: CGFloat = 12
        let labelH: CGFloat = 24

        let totalW = Int(CGFloat(cols) * tileW + CGFloat(cols + 1) * pad)
        let totalH = Int(CGFloat(rows) * (tileH + labelH) + CGFloat(rows + 1) * pad)

        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: totalW,
            pixelsHigh: totalH,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else { return nil }

        NSGraphicsContext.saveGraphicsState()
        if let ctx = NSGraphicsContext(bitmapImageRep: rep) {
            NSGraphicsContext.current = ctx
            NSColor(calibratedRed: 0.06, green: 0.07, blue: 0.11, alpha: 1.0).setFill()
            NSRect(x: 0, y: 0, width: totalW, height: totalH).fill()

            let textAttrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.monospacedSystemFont(ofSize: 13, weight: .semibold),
                .foregroundColor: NSColor.white.withAlphaComponent(0.92)
            ]

            for (idx, item) in frames.enumerated() {
                let col = idx % cols
                let row = idx / cols
                let x = pad + CGFloat(col) * (tileW + pad)
                // CoreGraphics origin is bottom-left
                let yTop = CGFloat(totalH) - pad - CGFloat(row) * (tileH + labelH + pad)
                let imgRect = NSRect(x: x, y: yTop - tileH, width: tileW, height: tileH)
                item.1.draw(in: imgRect, from: .zero, operation: .copy, fraction: 1.0)

                let labelRect = NSRect(x: x + 4, y: yTop - tileH - labelH + 4, width: tileW - 8, height: labelH - 4)
                (item.0 as NSString).draw(in: labelRect, withAttributes: textAttrs)
            }
        }
        NSGraphicsContext.restoreGraphicsState()

        return rep.representation(using: .jpeg, properties: [.compressionFactor: 0.82])
    }

    private static func sanitizeFileName(_ raw: String) -> String {
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-_."))
        let cleaned = raw.unicodeScalars.map { allowed.contains($0) ? Character($0) : "_" }
        return String(cleaned).trimmingCharacters(in: CharacterSet(charactersIn: "._"))
    }
}
