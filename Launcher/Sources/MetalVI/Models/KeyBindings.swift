import Foundation

/// The keyboard and mouse map of the game's stand-in pad, as the runtime reads it from
/// `XH_KEY_MAP` (`<control>=<key>|<key>;...`: a control named there replaces all its default
/// keys, one not named keeps them). The defaults here are the runtime's own (`default_map` in
/// victory-hle `gameinput.rs`, with the play keys on); only controls that differ are written.
struct PadControl: Identifiable {
    /// The runtime's name for it.
    let id: String
    let pad: String
    let action: String
    let defaults: [String]
}

enum PadControlGroup: String, CaseIterable, Identifiable {
    case buttons = "Buttons"
    case triggers = "Shoulders & Triggers"
    case move = "Move (Left Stick)"
    case look = "Look (Right Stick)"
    case dpad = "D-Pad"
    var id: String { rawValue }
}

enum KeyBindings {
    static let mapKey = "XH_KEY_MAP"
    static let sensitivityKey = "XH_MOUSE_SENS"
    static let invertKey = "XH_MOUSE_INVERT_Y"
    static let mouseLookKey = "XH_MOUSE_LOOK"
    /// The keys that free the pointer from the game, joined by `+` (the runtime's default when
    /// unset: `Ctrl+Alt`, Control+Option as in VMware; `off` for none).
    static let releaseKey = "XH_MOUSE_RELEASE"
    static let releaseDefault = "Ctrl+Alt"

    /// How a release combo is shown: `Ctrl+Alt` as "Control + Option".
    static func displayCombo(_ spec: String) -> String {
        let trimmed = spec.trimmingCharacters(in: .whitespaces)
        if trimmed.isEmpty { return displayCombo(releaseDefault) }
        if trimmed.lowercased() == "off" { return "Off" }
        return trimmed.split(separator: "+").map { part -> String in
            switch String(part) {
            case "Ctrl": return "Control"
            case "Alt": return "Option"
            case "Shift": return "Shift"
            case "Cmd": return "Command"
            default: return display(String(part))
            }
        }.joined(separator: " + ")
    }

    static let groups: [(PadControlGroup, [PadControl])] = [
        (.buttons, [
            PadControl(id: "A", pad: "A", action: "Accept / Sprint", defaults: ["Enter", "Space"]),
            PadControl(id: "B", pad: "B", action: "Back / Melee", defaults: ["Backspace"]),
            PadControl(id: "X", pad: "X", action: "Jump / Reload", defaults: ["X", "R"]),
            PadControl(id: "Y", pad: "Y", action: "Enter / Exit Vehicle", defaults: ["Y", "F"]),
            PadControl(id: "Menu", pad: "Menu", action: "Pause Menu", defaults: ["Esc", "P"]),
            PadControl(id: "View", pad: "View", action: "Map / Camera", defaults: ["Tab"]),
            PadControl(id: "LS", pad: "L3", action: "Crouch / Horn", defaults: ["G"]),
            PadControl(id: "RS", pad: "R3", action: "Look Behind", defaults: ["H", "Mouse3"]),
        ]),
        (.triggers, [
            PadControl(id: "LB", pad: "LB", action: "Weapon Wheel / Cover", defaults: ["Q"]),
            PadControl(id: "RB", pad: "RB", action: "Cover / Handbrake", defaults: ["E"]),
            PadControl(id: "LT", pad: "LT", action: "Aim / Brake", defaults: ["Z", "LCtrl", "RCtrl", "Mouse2"]),
            PadControl(id: "RT", pad: "RT", action: "Fire / Gas", defaults: ["C", "LShift", "RShift", "Mouse1"]),
        ]),
        (.move, [
            PadControl(id: "MoveUp", pad: "LS ↑", action: "Forward", defaults: ["W"]),
            PadControl(id: "MoveDown", pad: "LS ↓", action: "Back", defaults: ["S"]),
            PadControl(id: "MoveLeft", pad: "LS ←", action: "Left", defaults: ["A"]),
            PadControl(id: "MoveRight", pad: "LS →", action: "Right", defaults: ["D"]),
        ]),
        (.look, [
            PadControl(id: "LookUp", pad: "RS ↑", action: "Look Up (mouse too)", defaults: ["I"]),
            PadControl(id: "LookDown", pad: "RS ↓", action: "Look Down", defaults: ["K"]),
            PadControl(id: "LookLeft", pad: "RS ←", action: "Look Left", defaults: ["J"]),
            PadControl(id: "LookRight", pad: "RS →", action: "Look Right", defaults: ["L"]),
        ]),
        (.dpad, [
            PadControl(id: "DUp", pad: "D ↑", action: "Phone", defaults: ["Up"]),
            PadControl(id: "DDown", pad: "D ↓", action: "Down", defaults: ["Down"]),
            PadControl(id: "DLeft", pad: "D ←", action: "Left", defaults: ["Left"]),
            PadControl(id: "DRight", pad: "D →", action: "Right", defaults: ["Right"]),
        ]),
    ]

    static let all: [PadControl] = groups.flatMap { $0.1 }

    /// Keys of every control, from a stored `XH_KEY_MAP`.
    static func parse(_ spec: String) -> [String: [String]] {
        var map = Dictionary(uniqueKeysWithValues: all.map { ($0.id, $0.defaults) })
        for entry in spec.split(whereSeparator: { $0 == ";" || $0 == "," }) {
            let parts = entry.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false)
            guard parts.count == 2,
                  let control = all.first(where: { $0.id.caseInsensitiveCompare(parts[0].trimmingCharacters(in: .whitespaces)) == .orderedSame })
            else { continue }
            map[control.id] = parts[1].split(separator: "|").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        }
        return map
    }

    /// `XH_KEY_MAP` for these keys: only the controls that differ from the defaults.
    static func serialize(_ map: [String: [String]]) -> String {
        all.compactMap { control in
            let keys = map[control.id] ?? control.defaults
            return keys == control.defaults ? nil : "\(control.id)=\(keys.joined(separator: "|"))"
        }.joined(separator: ";")
    }

    /// The runtime's key name for a macOS key code (ANSI positions), `nil` for keys it does
    /// not read.
    static func name(forKeyCode code: UInt16) -> String? {
        if let letter = letters[code] { return letter }
        return named[code]
    }

    private static let letters: [UInt16: String] = [
        0x00: "A", 0x0B: "B", 0x08: "C", 0x02: "D", 0x0E: "E", 0x03: "F", 0x05: "G", 0x04: "H", 0x22: "I",
        0x26: "J", 0x28: "K", 0x25: "L", 0x2E: "M", 0x2D: "N", 0x1F: "O", 0x23: "P", 0x0C: "Q", 0x0F: "R",
        0x01: "S", 0x11: "T", 0x20: "U", 0x09: "V", 0x0D: "W", 0x07: "X", 0x10: "Y", 0x06: "Z",
        0x1D: "0", 0x12: "1", 0x13: "2", 0x14: "3", 0x15: "4", 0x17: "5", 0x16: "6", 0x1A: "7", 0x1C: "8", 0x19: "9",
    ]

    private static let named: [UInt16: String] = [
        0x24: "Enter", 0x4C: "Enter", 0x35: "Esc", 0x30: "Tab", 0x33: "Backspace", 0x31: "Space",
        0x7E: "Up", 0x7D: "Down", 0x7B: "Left", 0x7C: "Right",
        0x38: "LShift", 0x3C: "RShift", 0x3B: "LCtrl", 0x3E: "RCtrl", 0x3A: "LAlt", 0x3D: "RAlt",
        0x73: "Home", 0x77: "End", 0x74: "PageUp", 0x79: "PageDown", 0x75: "Delete",
        0x7A: "F1", 0x78: "F2", 0x63: "F3", 0x76: "F4", 0x60: "F5", 0x61: "F6", 0x62: "F7", 0x64: "F8",
        0x65: "F9", 0x6D: "F10", 0x67: "F11", 0x6F: "F12",
        0x1B: "Minus", 0x18: "Equals", 0x2B: "Comma", 0x2F: "Period", 0x2C: "Slash", 0x29: "Semicolon",
        0x27: "Quote", 0x21: "LBracket", 0x1E: "RBracket", 0x2A: "Backslash", 0x32: "Grave", 0x39: "CapsLock",
    ]

    /// How a key name is shown.
    static func display(_ key: String) -> String {
        switch key {
        case "Mouse1": return "Left Click"
        case "Mouse2": return "Right Click"
        case "Mouse3": return "Middle Click"
        case "LShift": return "L Shift"
        case "RShift": return "R Shift"
        case "LCtrl": return "L Ctrl"
        case "RCtrl": return "R Ctrl"
        case "LAlt": return "L Option"
        case "RAlt": return "R Option"
        case "Backspace": return "Delete ⌫"
        case "Delete": return "Fwd Delete"
        case "Up": return "↑"
        case "Down": return "↓"
        case "Left": return "←"
        case "Right": return "→"
        case "LBracket": return "["
        case "RBracket": return "]"
        case "Minus": return "-"
        case "Equals": return "="
        case "Comma": return ","
        case "Period": return "."
        case "Slash": return "/"
        case "Semicolon": return ";"
        case "Quote": return "'"
        case "Backslash": return "\\"
        case "Grave": return "`"
        default: return key
        }
    }
}
