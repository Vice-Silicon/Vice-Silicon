import Foundation

/// The three ways to play the launcher offers on its front page. Each one is an existing
/// preset of `EnvCatalog.presets` (the same values as play.sh and play_presets.sh); no
/// tuning number is defined here.
enum PlayMode: String, CaseIterable, Identifiable, Codable {
    /// play.sh's default: 854x480 inside, MetalFX up to 1080p, no frame generation.
    case smooth
    /// play_presets.sh `fast`: the same picture plus MetalFX 2x frame generation.
    case extraSpeed
    /// play_presets.sh `quality`: 1344x756 inside, the title's full indirect light.
    case highDetail

    var id: String { rawValue }

    /// The preset in `EnvCatalog.presets` this mode applies.
    var presetID: String {
        switch self {
        case .smooth: return "m4_air_16gb"
        case .extraSpeed: return "m4_air_16gb_fg"
        case .highDetail: return "quality_756"
        }
    }

    var title: String {
        switch self {
        case .smooth: return "Smooth"
        case .extraSpeed: return "Extra Speed"
        case .highDetail: return "High Detail"
        }
    }

    var tag: String {
        switch self {
        case .smooth: return "Recommended for 16 GB"
        case .extraSpeed: return "Frame Gen"
        case .highDetail: return "24 GB+ Macs"
        }
    }

    var icon: String {
        switch self {
        case .smooth: return "wind"
        case .extraSpeed: return "hare.fill"
        case .highDetail: return "sparkles"
        }
    }

    /// What the mode does, in plain words.
    var summary: String {
        switch self {
        case .smooth:
            return "Balanced picture. The game draws at 854×480 and MetalFX upscales it to 1080p."
        case .extraSpeed:
            return "Smooth, plus MetalFX 2x frame generation: one made-up frame between each pair. Fast motion can tear the picture."
        case .highDetail:
            return "Sharper: draws at 1344×756 with the game's full lighting. Slower, and uses more memory."
        }
    }

    /// The variables any mode sets. Everything else (ray tracing, the memory guard, the
    /// keyboard map) is left as the user has it.
    static let keys = ["XH_TITLE_RENDER_SCALE", "XH_GPU_FRAMEGEN", "XH_GPU_UPSCALER", "XH_TITLE_GI", "XH_MEM_PIN_MAX_MB"]

    /// The values this mode gives `keys`: the preset's override, else the catalog's
    /// recommended value (the play.sh default).
    var values: [String: String] {
        let overrides = EnvCatalog.presets.first(where: { $0.id == presetID })?.overrides ?? [:]
        var result: [String: String] = [:]
        for key in Self.keys {
            result[key] = overrides[key] ?? EnvCatalog.byKey[key]?.recommendedValue ?? ""
        }
        // On 16 GB Macs a mode does not wire more game memory than the 16 GB default
        // (some presets ask for 8000 MB).
        if MacInfo.hasSixteenGBOrLess,
           let pin = Int(result["XH_MEM_PIN_MAX_MB"] ?? ""),
           let cap = Int(MemoryDefaults.pinMaxMB),
           pin > cap {
            result["XH_MEM_PIN_MAX_MB"] = String(cap)
        }
        return result
    }

    /// The mode suggested for this Mac's memory (the cards' own labels: under 24 GB, Smooth).
    static var recommendedForThisMac: PlayMode {
        MacInfo.memoryGB >= 24 ? .highDetail : .smooth
    }

    /// The mode whose picture settings the given values already hold (the memory guard
    /// is not compared: the user may move it on its own).
    static func matching(_ envValues: [String: String]) -> PlayMode? {
        allCases.first { mode in
            mode.values.allSatisfy { key, value in
                key == "XH_MEM_PIN_MAX_MB"
                    || (envValues[key] ?? EnvCatalog.byKey[key]?.recommendedValue ?? "") == value
            }
        }
    }
}
