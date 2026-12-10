import Foundation

enum RenderMode: String, CaseIterable, Identifiable, Codable {
    case lit
    case wire
    case solid
    case null

    var id: String { rawValue }

    var label: String {
        switch self {
        case .lit: return "Lit (Full)"
        case .wire: return "Wireframe"
        case .solid: return "Solid Clay"
        case .null: return "Null GPU"
        }
    }

    var shortLabel: String {
        switch self {
        case .lit: return "Lit"
        case .wire: return "Wire"
        case .solid: return "Solid"
        case .null: return "Null"
        }
    }

    var oneLiner: String {
        switch self {
        case .lit: return "Full console-look lit view with AIR shaders, Metal RT, and MetalFX."
        case .wire: return "Fast wireframe geometry view (skips shading, RT, and post)."
        case .solid: return "Untextured grey solid geometry view of the world."
        case .null: return "Headless renderer (audio and game logic only)."
        }
    }

    var icon: String {
        switch self {
        case .lit: return "sun.max.fill"
        case .wire: return "cube.transparent"
        case .solid: return "cube.fill"
        case .null: return "speaker.wave.3.fill"
        }
    }
}

enum LaunchBehavior: String, CaseIterable, Identifiable, Codable {
    case quitOnLaunch
    case minimizeOnLaunch
    case hideAndReopenOnExit

    var id: String { rawValue }

    var label: String {
        switch self {
        case .quitOnLaunch: return "Quit"
        case .minimizeOnLaunch: return "Minimize"
        case .hideAndReopenOnExit: return "Hide & Reopen"
        }
    }

    var description: String {
        switch self {
        case .quitOnLaunch: return "Closes immediately after launch (0% RAM/CPU usage)."
        case .minimizeOnLaunch: return "Minimizes to Dock while you play."
        case .hideAndReopenOnExit: return "Hides during play and pops back up when the game closes."
        }
    }

    var icon: String {
        switch self {
        case .quitOnLaunch: return "power"
        case .minimizeOnLaunch: return "minus.circle"
        case .hideAndReopenOnExit: return "arrow.uturn.backward.circle"
        }
    }
}

struct CustomEnvVar: Identifiable, Codable, Hashable {
    var id: UUID = UUID()
    var key: String
    var value: String
    var enabled: Bool = true
}

struct RunRecord: Codable, Identifiable {
    var id: UUID = UUID()
    var runName: String
    var startedAt: Date
    var runDirectory: String
    var logPath: String
    var screenshotDir: String?
    var renderMode: RenderMode
    var binaryPath: String
}

struct CollectedZipRecord: Codable, Identifiable {
    var id: UUID = UUID()
    var runName: String
    var zipPath: String
    var createdAt: Date
    var sizeBytes: Int64
    var includedFilesCount: Int
}

struct LauncherConfig: Codable {
    var dumpFolderPath: String?
    var xhostBinaryPath: String?
    var renderMode: RenderMode = .lit
    var launchBehavior: LaunchBehavior = .quitOnLaunch
    var recordNextRun: Bool = false
    var envValues: [String: String] = EnvCatalog.recommendedValues()
    var customEnvVars: [CustomEnvVar] = []
    var brotherLockEnabled: Bool = true
    var brotherLockPin: String = ""
    var saveStateName: String = "user_state"
    var lastRun: RunRecord?
    var collectedZips: [CollectedZipRecord] = []
    /// The runtime build for which the user chose to play without preparing shaders
    /// (`ShaderStore.runtimeIdentity`), so that Play does not ask again for that build.
    var warmupDeclinedFor: String?
    /// The way-to-play card chosen on the front page (nil: settings that match none of them).
    var playMode: PlayMode?

    init() {}

    /// Resilient decoder: an unknown enum case or missing field from another launcher build
    /// falls back to its default instead of wiping the entire config (including XH_TITLE_OUTPUT).
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        dumpFolderPath = try c.decodeIfPresent(String.self, forKey: .dumpFolderPath)
        xhostBinaryPath = try c.decodeIfPresent(String.self, forKey: .xhostBinaryPath)
        renderMode = (try? c.decodeIfPresent(RenderMode.self, forKey: .renderMode)) ?? .lit
        launchBehavior = (try? c.decodeIfPresent(LaunchBehavior.self, forKey: .launchBehavior)) ?? .quitOnLaunch
        recordNextRun = (try? c.decodeIfPresent(Bool.self, forKey: .recordNextRun)) ?? false
        envValues = (try? c.decodeIfPresent([String: String].self, forKey: .envValues)) ?? EnvCatalog.recommendedValues()
        customEnvVars = (try? c.decodeIfPresent([CustomEnvVar].self, forKey: .customEnvVars)) ?? []
        brotherLockEnabled = (try? c.decodeIfPresent(Bool.self, forKey: .brotherLockEnabled)) ?? true
        brotherLockPin = (try? c.decodeIfPresent(String.self, forKey: .brotherLockPin)) ?? ""
        saveStateName = (try? c.decodeIfPresent(String.self, forKey: .saveStateName)) ?? "user_state"
        lastRun = try? c.decodeIfPresent(RunRecord.self, forKey: .lastRun)
        collectedZips = (try? c.decodeIfPresent([CollectedZipRecord].self, forKey: .collectedZips)) ?? []
        warmupDeclinedFor = try? c.decodeIfPresent(String.self, forKey: .warmupDeclinedFor)
        playMode = (try? c.decodeIfPresent(PlayMode.self, forKey: .playMode)) ?? nil
    }

    /// MetalVI's settings file, in its data folder (`MetalVIData`: Application Support unless
    /// the user chose another folder).
    static var configURL: URL {
        MetalVIData.configURL
    }

    /// Where MetalVI keeps the saves it runs the game with: `Saves` in its data folder
    /// (`~/Library/Application Support/MetalVI/Saves` by default), not the game folder.
    /// Found at run time; nothing of it is in the bundle.
    static var savesURL: URL { MetalVIData.savesURL }

    static func load() -> LauncherConfig {
        guard let data = try? Data(contentsOf: configURL),
              var decoded = try? JSONDecoder().decode(LauncherConfig.self, from: data) else {
            return LauncherConfig()
        }
        // Backfill any newly added catalog variables with their recommended defaults
        for def in EnvCatalog.all where decoded.envValues[def.key] == nil {
            decoded.envValues[def.key] = def.recommendedValue
        }
        if decoded.envValues["XH_GPU_TIMES"] == "0" {
            decoded.envValues["XH_GPU_TIMES"] = ""
        }
        if decoded.envValues["XH_TITLE_OUTPUT"]?.trimmingCharacters(in: .whitespaces).lowercased() == "1920x1080" {
            decoded.envValues["XH_TITLE_OUTPUT"] = ""
        }
        // Prune deleted/missing zip bundles and stale unlogged run records (no ghost rows)
        let fm = FileManager.default
        decoded.collectedZips.removeAll { !fm.fileExists(atPath: $0.zipPath) }
        if let last = decoded.lastRun, !fm.fileExists(atPath: last.logPath) {
            decoded.lastRun = nil
        }
        return decoded
    }

    func save() {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        if let data = try? encoder.encode(self) {
            try? data.write(to: Self.configURL, options: .atomic)
        }
    }
}
