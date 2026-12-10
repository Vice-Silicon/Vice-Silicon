import Foundation

enum CheckSeverity: String {
    case ok
    case warning
    case missing
}

struct RomCheckItem: Identifiable {
    let id: String
    let label: String
    let detail: String
    let required: Bool
    let severity: CheckSeverity
    let sizeBytes: Int64?
}

struct DetectedBinary: Identifiable, Hashable {
    let id: String
    let path: String
    let worktree: String
    let profile: String
    let modifiedAt: Date
    let isRecommended: Bool

    var displayName: String {
        "\(worktree) (\(profile))" + (isRecommended ? " ★" : "")
    }
}

struct RomValidationReport {
    let folderPath: String
    let gameTitle: String
    let gameVersion: String
    let items: [RomCheckItem]
    let totalVerifiedBytes: Int64
    let detectedBinaries: [DetectedBinary]
    let defaultBinaryPath: String?
    let splashImagePath: String?
    let logoImagePath: String?
    let saveStates: [String]
    let checkedAt: Date

    var isPlayable: Bool {
        !items.contains(where: { $0.required && $0.severity == .missing })
    }

    var missingRequiredCount: Int {
        items.filter { $0.required && $0.severity == .missing }.count
    }

    var warningCount: Int {
        items.filter { $0.severity == .warning }.count
    }

    var formattedTotalSize: String {
        ByteCountFormatter.string(fromByteCount: totalVerifiedBytes, countStyle: .file)
    }
}

enum RomValidator {
    static func validate(folderPath: String, customBinaryPath: String? = nil) -> RomValidationReport {
        let fm = FileManager.default
        let root = URL(fileURLWithPath: folderPath, isDirectory: true)
        var items: [RomCheckItem] = []
        var totalBytes: Int64 = 0

        func fileSize(_ url: URL) -> Int64? {
            guard let attrs = try? fm.attributesOfItem(atPath: url.path),
                  let size = attrs[.size] as? NSNumber else { return nil }
            return size.int64Value
        }

        // 1. Main Scarlett Executable (REQUIRED)
        let exeURL = root.appendingPathComponent("game_scarlett_master.exe")
        if fm.fileExists(atPath: exeURL.path), let sz = fileSize(exeURL), sz > 10_000_000 {
            totalBytes += sz
            items.append(RomCheckItem(
                id: "exe",
                label: "game_scarlett_master.exe",
                detail: "Scarlett executable verified (\(ByteCountFormatter.string(fromByteCount: sz, countStyle: .file)))",
                required: true,
                severity: .ok,
                sizeBytes: sz
            ))
        } else if fm.fileExists(atPath: exeURL.path) {
            items.append(RomCheckItem(
                id: "exe",
                label: "game_scarlett_master.exe",
                detail: "Found file, but size looks unexpectedly small or incomplete.",
                required: true,
                severity: .warning,
                sizeBytes: fileSize(exeURL)
            ))
        } else {
            items.append(RomCheckItem(
                id: "exe",
                label: "game_scarlett_master.exe",
                detail: "Missing required Scarlett game executable in this folder.",
                required: true,
                severity: .missing,
                sizeBytes: nil
            ))
        }

        // 2. Core Data RPFs (REQUIRED — matches real Xbox Series S layout)
        let requiredRPFs = ["common.rpf", "data.rpf", "appdata0.rpf"]
        let worldRPFs = ["levels.rpf", "audio.rpf", "anim.rpf"]

        var corePresent = 0
        var coreBytes: Int64 = 0
        var missingCore: [String] = []
        for rpf in requiredRPFs {
            let url = root.appendingPathComponent(rpf)
            if fm.fileExists(atPath: url.path), let sz = fileSize(url), sz > 0 {
                corePresent += 1
                coreBytes += sz
                totalBytes += sz
            } else {
                missingCore.append(rpf)
            }
        }
        items.append(RomCheckItem(
            id: "core_rpfs",
            label: "Core Data Archives (\(corePresent)/\(requiredRPFs.count))",
            detail: missingCore.isEmpty
                ? "common, data & appdata0 RPFs verified (\(ByteCountFormatter.string(fromByteCount: coreBytes, countStyle: .file)))"
                : "Missing required archives: \(missingCore.joined(separator: ", "))",
            required: true,
            severity: missingCore.isEmpty ? .ok : .missing,
            sizeBytes: coreBytes
        ))

        var worldPresent = 0
        var worldBytes: Int64 = 0
        var missingWorld: [String] = []
        for rpf in worldRPFs {
            let url = root.appendingPathComponent(rpf)
            if fm.fileExists(atPath: url.path), let sz = fileSize(url), sz > 0 {
                worldPresent += 1
                worldBytes += sz
                totalBytes += sz
            } else {
                missingWorld.append(rpf)
            }
        }
        items.append(RomCheckItem(
            id: "world_rpfs",
            label: "World, Audio & Asset Packs (\(worldPresent)/\(worldRPFs.count))",
            detail: missingWorld.isEmpty
                ? "levels, audio & anim RPFs verified (\(ByteCountFormatter.string(fromByteCount: worldBytes, countStyle: .file)))"
                : "Missing world archives: \(missingWorld.joined(separator: ", "))",
            required: true,
            severity: missingWorld.isEmpty ? .ok : .missing,
            sizeBytes: worldBytes
        ))

        // 3. data/ directory (REQUIRED)
        let dataDir = root.appendingPathComponent("data", isDirectory: true)
        var isDir: ObjCBool = false
        let hasDataDir = fm.fileExists(atPath: dataDir.path, isDirectory: &isDir) && isDir.boolValue
        let dataContents = (try? fm.contentsOfDirectory(atPath: dataDir.path))?.filter { !$0.hasPrefix(".") } ?? []
        items.append(RomCheckItem(
            id: "data_dir",
            label: "data/ Folder",
            detail: hasDataDir && !dataContents.isEmpty
                ? "Found data directory (\(dataContents.joined(separator: ", ")))"
                : "Missing data/ folder needed to boot the game.",
            required: true,
            severity: (hasDataDir && !dataContents.isEmpty) ? .ok : .missing,
            sizeBytes: nil
        ))

        // 4. Scarlett DLLs & MicrosoftGame.Config
        let dlls = ["Bink2Scarlett.dll", "XboxBvhBuilder.dll", "amd_fidelityfx_upscaler_xbox.dll"]
        let presentDlls = dlls.filter { fm.fileExists(atPath: root.appendingPathComponent($0).path) }
        items.append(RomCheckItem(
            id: "dlls",
            label: "Scarlett Runtime DLLs (\(presentDlls.count)/\(dlls.count))",
            detail: presentDlls.count == dlls.count
                ? "Bink2, XboxBvhBuilder & FidelityFX DLLs ready"
                : "Some runtime DLLs missing: \(dlls.filter { !presentDlls.contains($0) }.joined(separator: ", "))",
            required: false,
            severity: presentDlls.count == dlls.count ? .ok : .warning,
            sizeBytes: nil
        ))

        // 5. Parse MicrosoftGame.Config
        var gameTitle = "Grand Theft Auto VI"
        var gameVersion = "Scarlett"
        let configURL = root.appendingPathComponent("MicrosoftGame.Config")
        if let xml = try? String(contentsOf: configURL, encoding: .utf8) {
            if let name = extractXMLAttribute("DefaultDisplayName", from: xml) {
                gameTitle = name
            }
            if let ver = extractXMLAttribute("Version", from: xml) {
                gameVersion = "v\(ver) • Scarlett"
            }
            items.append(RomCheckItem(
                id: "msconfig",
                label: "MicrosoftGame.Config",
                detail: "\(gameTitle) (\(gameVersion))",
                required: false,
                severity: .ok,
                sizeBytes: fileSize(configURL)
            ))
        } else {
            items.append(RomCheckItem(
                id: "msconfig",
                label: "MicrosoftGame.Config",
                detail: "Optional title metadata file not found.",
                required: false,
                severity: .warning,
                sizeBytes: nil
            ))
        }

        // 6. Use the bundled native/metal build as the main xhost (plus live wt/native if present)
        let bundled = BundledRuntime.inspect()
        var detectedBinaries: [DetectedBinary] = []
        if let bundledBin = bundled.xhostPath {
            let mod = (try? fm.attributesOfItem(atPath: bundledBin)[.modificationDate] as? Date) ?? Date()
            let stampLabel = bundled.buildStamp ?? "native/metal"
            detectedBinaries.append(DetectedBinary(
                id: bundledBin,
                path: bundledBin,
                worktree: "Bundled",
                profile: stampLabel,
                modifiedAt: mod,
                isRecommended: true
            ))
        }
        let nativeLiveBin = root.appendingPathComponent("wt/native/host/target/aarch64-apple-darwin/fast/xhost").path
        if fm.isExecutableFile(atPath: nativeLiveBin) {
            let mod = (try? fm.attributesOfItem(atPath: nativeLiveBin)[.modificationDate] as? Date) ?? .distantPast
            detectedBinaries.append(DetectedBinary(
                id: nativeLiveBin,
                path: nativeLiveBin,
                worktree: "wt/native",
                profile: "fast",
                modifiedAt: mod,
                isRecommended: detectedBinaries.isEmpty
            ))
        }

        let defaultBin = detectedBinaries.first(where: { $0.isRecommended })?.path
            ?? detectedBinaries.first?.path
        let activeBin = (customBinaryPath?.isEmpty == false && fm.isExecutableFile(atPath: customBinaryPath!))
            ? customBinaryPath
            : defaultBin

        if let bin = activeBin, fm.isExecutableFile(atPath: bin) {
            let isBundledActive = (bin == bundled.xhostPath)
            let labelDetail: String
            if isBundledActive {
                let stamp = bundled.buildStamp.map { " (\($0))" } ?? ""
                labelDetail = "Using embedded standalone xhost inside app bundle\(stamp)"
            } else {
                let shortRel = bin.replacingOccurrences(of: root.path + "/", with: "")
                labelDetail = "Found executable at \(shortRel) (\(detectedBinaries.count) build\(detectedBinaries.count == 1 ? "" : "s") available)"
            }
            items.append(RomCheckItem(
                id: "xhost",
                label: "Native Metal Host (xhost)",
                detail: labelDetail,
                required: true,
                severity: .ok,
                sizeBytes: fileSize(URL(fileURLWithPath: bin))
            ))
        } else {
            items.append(RomCheckItem(
                id: "xhost",
                label: "Native Metal Host (xhost)",
                detail: "No xhost binary found (neither bundled nor under wt/). Pick one in Settings.",
                required: true,
                severity: .missing,
                sizeBytes: nil
            ))
        }

        // 7. Metal Shader Converter (libmetalirconverter.dylib)
        if let dylibPath = BundledRuntime.resolvedMetalConverterPath() {
            let isBundledDylib = (dylibPath == bundled.metalIRConverterPath)
            items.append(RomCheckItem(
                id: "metalirconverter",
                label: "Metal Shader Converter (libmetalirconverter)",
                detail: isBundledDylib
                    ? "Embedded inside app bundle — works with zero extra tools installed"
                    : "Found system library at \(dylibPath)",
                required: true,
                severity: .ok,
                sizeBytes: fileSize(URL(fileURLWithPath: dylibPath))
            ))
        } else {
            items.append(RomCheckItem(
                id: "metalirconverter",
                label: "Metal Shader Converter (libmetalirconverter)",
                detail: "Missing libmetalirconverter.dylib (rebuild launcher with build_app.sh to embed it).",
                required: true,
                severity: .missing,
                sizeBytes: nil
            ))
        }

        // 8. Shader Cache & Native Metallibs (Optional)
        let dumpMetallibDirect = root.appendingPathComponent("analysis/shaders/native-metallib-81-direct")
        let dumpMetallib81 = root.appendingPathComponent("analysis/shaders/native-metallib-81")
        let dumpMetallibPlay = root.appendingPathComponent("analysis/shaders/native-metallib-play")
        let dumpMetallibDir = fm.fileExists(atPath: dumpMetallibDirect.path)
            ? dumpMetallibDirect
            : (fm.fileExists(atPath: dumpMetallib81.path) ? dumpMetallib81 : dumpMetallibPlay)
        let hasWorkspaceMetallibs = fm.fileExists(atPath: dumpMetallibDir.path)
        let hasBundledMetallibs = (bundled.nativeMetallibDirectDir != nil || bundled.nativeMetallibMirrorDir != nil)
        let hasMetallibs = hasBundledMetallibs || hasWorkspaceMetallibs
        let metallibCount = hasBundledMetallibs
            ? bundled.nativeMetallibCount
            : BundledRuntime.countMetallibs(in: dumpMetallibDir.path)
        let metallibSource = hasBundledMetallibs ? "bundled direct + mirror ABI" : "workspace"
        let shaderCacheDir = root.appendingPathComponent("analysis/shaders/shader-metal-cache")
        let hasCache = fm.fileExists(atPath: shaderCacheDir.path)
        items.append(RomCheckItem(
            id: "shaders",
            label: "Metal Shader Cache & Native Kernels",
            detail: hasMetallibs && hasCache
                ? "AIR shader cache & \(metallibCount) hand-written Metal kernels ready (\(metallibSource))"
                : (hasMetallibs ? "\(metallibCount) hand-written Metal kernels ready (\(metallibSource)); shader cache builds on first play" : "Will generate shader cache on first run"),
            required: false,
            severity: hasMetallibs ? .ok : .warning,
            sizeBytes: nil
        ))

        // Artwork
        let splashPath = root.appendingPathComponent("xbs_splash.png").path
        let logoPath = root.appendingPathComponent("xbs_logo_480.png").path

        // Save States
        var states = ["user_state"]
        let backupRoot = root.appendingPathComponent("analysis/host/draw_run/state_backup")
        if let entries = try? fm.contentsOfDirectory(atPath: backupRoot.path) {
            for entry in entries.sorted() where !entry.hasPrefix(".") {
                var d: ObjCBool = false
                if fm.fileExists(atPath: backupRoot.appendingPathComponent(entry).path, isDirectory: &d), d.boolValue {
                    states.append("backup:\(entry)")
                }
            }
        }

        return RomValidationReport(
            folderPath: folderPath,
            gameTitle: gameTitle,
            gameVersion: gameVersion,
            items: items,
            totalVerifiedBytes: totalBytes,
            detectedBinaries: detectedBinaries,
            defaultBinaryPath: defaultBin,
            splashImagePath: fm.fileExists(atPath: splashPath) ? splashPath : nil,
            logoImagePath: fm.fileExists(atPath: logoPath) ? logoPath : nil,
            saveStates: states,
            checkedAt: Date()
        )
    }

    static func scanXhostBinaries(root: URL) -> [DetectedBinary] {
        let fm = FileManager.default
        let wtDir = root.appendingPathComponent("wt", isDirectory: true)
        guard let worktrees = try? fm.contentsOfDirectory(atPath: wtDir.path) else { return [] }

        var results: [DetectedBinary] = []
        let profiles = ["fast", "release", "debug"]

        for wt in worktrees where !wt.hasPrefix(".") {
            for prof in profiles {
                let candidate = wtDir
                    .appendingPathComponent(wt)
                    .appendingPathComponent("host/target/aarch64-apple-darwin")
                    .appendingPathComponent(prof)
                    .appendingPathComponent("xhost")
                if fm.isExecutableFile(atPath: candidate.path) {
                    let mod = (try? fm.attributesOfItem(atPath: candidate.path)[.modificationDate] as? Date) ?? .distantPast
                    let isRec = (wt == "native" && prof == "fast")
                    results.append(DetectedBinary(
                        id: candidate.path,
                        path: candidate.path,
                        worktree: wt,
                        profile: prof,
                        modifiedAt: mod,
                        isRecommended: isRec
                    ))
                }
            }
        }

        return results.sorted { lhs, rhs in
            if lhs.isRecommended != rhs.isRecommended { return lhs.isRecommended }
            if lhs.profile != rhs.profile {
                let rank: (String) -> Int = { $0 == "fast" ? 0 : ($0 == "release" ? 1 : 2) }
                if rank(lhs.profile) != rank(rhs.profile) { return rank(lhs.profile) < rank(rhs.profile) }
            }
            return lhs.modifiedAt > rhs.modifiedAt
        }
    }

    private static func extractXMLAttribute(_ attr: String, from xml: String) -> String? {
        let pattern = "\\b\(attr)=\"([^\"]+)\""
        guard let regex = try? NSRegularExpression(pattern: pattern),
              let match = regex.firstMatch(in: xml, range: NSRange(xml.startIndex..., in: xml)),
              let range = Range(match.range(at: 1), in: xml) else {
            return nil
        }
        return String(xml[range])
    }
}
