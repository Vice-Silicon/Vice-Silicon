import Foundation

/// Where MetalVI keeps what it writes: its settings (`config.json`), the saves it runs the
/// game with (`Saves`), the game's prepared shaders (`ShaderCache`) and the warm-up pass's
/// own scratch files (`Warmup`).
///
/// The folder is `~/Library/Application Support/MetalVI` unless the user chose another one
/// in Settings. The choice is one line of text in `data_location.txt` in that default
/// folder, read when MetalVI starts; nothing of it is in the app bundle.
enum MetalVIData {
    private static let lock = NSLock()
    private static var chosen: URL?
    private static var resolved = false

    /// `~/Library/Application Support/MetalVI`: the default data folder, and always the
    /// place of the one-line pointer to a chosen one.
    static var homeURL: URL {
        let fm = FileManager.default
        let appSupport = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
        let dir = appSupport.appendingPathComponent("MetalVI", isDirectory: true)
        try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
        migrateLegacyDataIfNeeded(to: dir, fileManager: fm)
        return dir
    }

    private static var legacyHomeURL: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
            .appendingPathComponent("Capri", isDirectory: true)
    }

    private static var pointerURL: URL { homeURL.appendingPathComponent("data_location.txt") }
    private static var legacyConfigURL: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
            .appendingPathComponent("GTAVILauncher/config.json")
    }
    private static var legacyPointerURL: URL { legacyHomeURL.appendingPathComponent("data_location.txt") }
    private static var legacyWarmupMarkerURL: URL { legacyHomeURL.appendingPathComponent("ShaderCache/capri-warmup.json") }
    private static var priorMetalWarmupMarkerURL: URL { legacyHomeURL.appendingPathComponent("ShaderCache/caprilauncher-warmup.json") }

    private static let migrationLock = NSLock()
    private static var didMigrateLegacyData = false

    private static func migrateLegacyDataIfNeeded(to destination: URL, fileManager fm: FileManager) {
        migrationLock.lock()
        defer { migrationLock.unlock() }
        guard !didMigrateLegacyData else { return }
        didMigrateLegacyData = true

        let source = legacyHomeURL
        guard fm.fileExists(atPath: source.path) || fm.fileExists(atPath: legacyConfigURL.path) else { return }
        let existingMetalConfig = destination.appendingPathComponent("config.json")
        let legacyConfig = fm.fileExists(atPath: source.appendingPathComponent("config.json").path)
            ? source.appendingPathComponent("config.json")
            : legacyConfigURL
        let hasMetalConfig = fm.fileExists(atPath: existingMetalConfig.path)
        var items: [(URL, URL)] = []
        if !hasMetalConfig { items.append((legacyConfig, existingMetalConfig)) }
        items.append(contentsOf: [
            (source.appendingPathComponent("Saves", isDirectory: true), destination.appendingPathComponent("Saves", isDirectory: true)),
            (source.appendingPathComponent("ShaderCache", isDirectory: true), destination.appendingPathComponent("ShaderCache", isDirectory: true)),
            (legacyWarmupMarkerURL, destination.appendingPathComponent("ShaderCache/metalvi-warmup.json")),
            (priorMetalWarmupMarkerURL, destination.appendingPathComponent("ShaderCache/metalvi-warmup.json")),
            (source.appendingPathComponent("Warmup", isDirectory: true), destination.appendingPathComponent("Warmup", isDirectory: true)),
        ])
        let legacyPointerExists = fm.fileExists(atPath: legacyPointerURL.path)
            && !fm.fileExists(atPath: destination.appendingPathComponent("data_location.txt").path)
        if legacyPointerExists {
            items.append((legacyPointerURL, destination.appendingPathComponent("data_location.txt")))
        }
        for (from, to) in items {
            guard fm.fileExists(atPath: from.path), !fm.fileExists(atPath: to.path) else { continue }
            do {
                try fm.createDirectory(at: to.deletingLastPathComponent(), withIntermediateDirectories: true)
                try fm.copyItem(at: from, to: to)
            } catch {
                try? fm.removeItem(at: to)
                didMigrateLegacyData = false
                return
            }
        }
    }

    private static func savedDataLocation() -> URL? {
        let text = (try? String(contentsOf: pointerURL, encoding: .utf8))
            ?? (try? String(contentsOf: legacyPointerURL, encoding: .utf8))
        guard let text else { return nil }
        let path = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return path.isEmpty ? nil : URL(fileURLWithPath: path, isDirectory: true)
    }

    /// The folder the user chose, as written down (nil: the default), whether or not it
    /// can be reached right now.
    static var chosenURL: URL? {
        lock.lock(); defer { lock.unlock() }
        if !resolved {
            resolved = true
            chosen = savedDataLocation()
        }
        return chosen
    }

    /// Whether a chosen folder is written down but cannot be used now (its disk is not
    /// connected, or the folder was removed). MetalVI then works from the default folder
    /// and leaves the choice as it is.
    static var chosenIsMissing: Bool {
        guard let url = chosenURL else { return false }
        return !usable(url)
    }

    static var isDefault: Bool { chosenURL == nil }

    /// The data folder in use.
    static var rootURL: URL {
        if let url = chosenURL, usable(url) { return url }
        return homeURL
    }

    static var configURL: URL { rootURL.appendingPathComponent("config.json") }

    static var savesURL: URL { made(rootURL.appendingPathComponent("Saves", isDirectory: true)) }

    /// The game's prepared shaders, a folder of their own in the data folder
    /// (`XH_SHADER_METAL_CACHE`).
    static var shaderCacheURL: URL { made(rootURL.appendingPathComponent("ShaderCache", isDirectory: true)) }

    /// The warm-up pass's throwaway save and its log.
    static var warmupURL: URL { made(rootURL.appendingPathComponent("Warmup", isDirectory: true)) }

    private static func made(_ url: URL) -> URL {
        try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    private static func usable(_ url: URL) -> Bool {
        var isDir: ObjCBool = false
        let fm = FileManager.default
        return fm.fileExists(atPath: url.path, isDirectory: &isDir) && isDir.boolValue && fm.isWritableFile(atPath: url.path)
    }

    /// The folder MetalVI would use for a folder picked in the panel: the folder itself when
    /// it is named MetalVI or already holds MetalVI's data, else a `MetalVI` folder inside it, so
    /// that a pick like "Games" does not get loose files.
    static func folder(forPicked picked: URL) -> URL {
        let fm = FileManager.default
        let holdsData = fm.fileExists(atPath: picked.appendingPathComponent("config.json").path)
            || fm.fileExists(atPath: picked.appendingPathComponent("Saves").path)
        if picked.lastPathComponent.lowercased() == "metalvi" || picked.lastPathComponent.lowercased() == "caprilauncher" || holdsData { return picked }
        return picked.appendingPathComponent("MetalVI", isDirectory: true)
    }

    enum MoveError: LocalizedError {
        case notWritable(String)
        case sameFolder
        case inside(String)

        var errorDescription: String? {
            switch self {
            case .notWritable(let path): return "MetalVI cannot write to \(path)."
            case .sameFolder: return "That is the folder already in use."
            case .inside(let what): return "The data folder cannot be inside \(what)."
            }
        }
    }

    struct MoveResult {
        var adoptedExisting = false
        var copiedSaves = false
        var movedShaders = false
        var notes: [String] = []
    }

    /// Makes `target` (nil: the default folder) the data folder.
    ///
    /// Settings and saves are copied, never moved: the old folder keeps its copy. Prepared
    /// shaders are moved (they are large and can be made again). Where the new folder
    /// already holds MetalVI data (a folder used before, or by another Mac's MetalVI), that
    /// data is used as it is and nothing is written over.
    /// Call it off the main thread: shaders moved to another disk are copied file by file.
    static func move(to target: URL?, status: (String) -> Void) throws -> MoveResult {
        let fm = FileManager.default
        let from = rootURL
        // (The default folder picked by hand is the default.)
        let target = target?.standardizedFileURL.path == homeURL.standardizedFileURL.path ? nil : target
        let to = target ?? homeURL
        if to.standardizedFileURL.path == from.standardizedFileURL.path {
            // (Back to a chosen folder that is in use, or to the default while on it.)
            if (target == nil) == isDefault { throw MoveError.sameFolder }
        }
        if to.standardizedFileURL.path.hasPrefix(Bundle.main.bundleURL.standardizedFileURL.path + "/") {
            throw MoveError.inside("the app itself")
        }
        do {
            try fm.createDirectory(at: to, withIntermediateDirectories: true)
        } catch {
            throw MoveError.notWritable(to.path)
        }
        guard fm.isWritableFile(atPath: to.path) else { throw MoveError.notWritable(to.path) }

        var result = MoveResult()
        let same = to.standardizedFileURL.path == from.standardizedFileURL.path
        if !same {
            // Settings
            let toConfig = to.appendingPathComponent("config.json")
            let fromConfig = from.appendingPathComponent("config.json")
            if fm.fileExists(atPath: toConfig.path) {
                result.adoptedExisting = true
            } else if fm.fileExists(atPath: fromConfig.path) {
                status("Copying settings…")
                try? fm.copyItem(at: fromConfig, to: toConfig)
            }
            // Saves
            let toSaves = to.appendingPathComponent("Saves", isDirectory: true)
            let fromSaves = from.appendingPathComponent("Saves", isDirectory: true)
            if fm.fileExists(atPath: toSaves.path) {
                result.adoptedExisting = true
            } else if fm.fileExists(atPath: fromSaves.path) {
                status("Copying saves…")
                do {
                    try fm.copyItem(at: fromSaves, to: toSaves)
                    result.copiedSaves = true
                } catch {
                    // (Half a copy of the saves is worse than none: the game would start from it.)
                    try? fm.removeItem(at: toSaves)
                    throw error
                }
            }
            // Prepared shaders
            let toShaders = to.appendingPathComponent("ShaderCache", isDirectory: true)
            let fromShaders = from.appendingPathComponent("ShaderCache", isDirectory: true)
            if fm.fileExists(atPath: fromShaders.path), !holdsFiles(toShaders) {
                status("Moving prepared shaders…")
                try? fm.removeItem(at: toShaders)
                do {
                    try fm.moveItem(at: fromShaders, to: toShaders)
                    result.movedShaders = true
                } catch {
                    result.notes.append("The prepared shaders could not be moved (\(error.localizedDescription)); they will be prepared again in the new folder.")
                }
            }
        }

        // The choice itself, last: until here a failure leaves MetalVI where it was.
        lock.lock()
        if target == nil {
            try? fm.removeItem(at: pointerURL)
            chosen = nil
        } else {
            try? (to.path + "\n").write(to: pointerURL, atomically: true, encoding: .utf8)
            chosen = to
        }
        resolved = true
        lock.unlock()
        return result
    }

    /// Whether `url` is a folder with at least one entry.
    static func holdsFiles(_ url: URL) -> Bool {
        guard let entries = try? FileManager.default.contentsOfDirectory(atPath: url.path) else { return false }
        return entries.contains { !$0.hasPrefix(".") }
    }

    /// The path as shown to the user: the home folder as `~`.
    static func display(_ url: URL) -> String {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        let path = url.path
        return path.hasPrefix(home) ? "~" + path.dropFirst(home.count) : path
    }
}
