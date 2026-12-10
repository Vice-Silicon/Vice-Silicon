import AppKit
import SwiftUI

/// Keyboard and mouse controls: every pad control with its keys (add a key by pressing it, or
/// a mouse button; remove one with its ×), mouse look and its sensitivity. Stored in the
/// launcher's settings and passed to the game as `XH_KEY_MAP`, `XH_MOUSE_SENS`,
/// `XH_MOUSE_INVERT_Y`, `XH_MOUSE_LOOK` and `XH_MOUSE_RELEASE` when it starts.
struct ControlsView: View {
    @EnvironmentObject var appState: AppState
    /// The control waiting for a key, and the key monitor while it waits.
    @State private var listening: String?
    @State private var monitor: Any?
    /// Recording the release combo: the modifiers seen held together so far, and its monitor.
    @State private var recordingRelease = false
    @State private var releasePeak: NSEvent.ModifierFlags = []
    @State private var releaseMonitor: Any?

    private var map: [String: [String]] {
        KeyBindings.parse(appState.config.envValues[KeyBindings.mapKey] ?? "")
    }

    var body: some View {
        ScrollView {
            VStack(spacing: 18) {
                header
                mouseCard
                ForEach(KeyBindings.groups, id: \.0) { group, controls in
                    VStack(alignment: .leading, spacing: 10) {
                        Text(group.rawValue)
                            .font(.system(size: 14, weight: .bold, design: .rounded))
                            .foregroundStyle(VicePalette.cyan)
                        ForEach(controls) { control in
                            row(control)
                        }
                    }
                    .padding(18)
                    .glassCard(cornerRadius: 20, tintOpacity: 0.25)
                }
            }
            .padding(22)
        }
        .onDisappear {
            stopListening()
            stopRecordingRelease()
        }
    }

    private var header: some View {
        HStack(spacing: 16) {
            ZStack {
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(VicePalette.magenta.opacity(0.18))
                    .frame(width: 54, height: 54)
                Image(systemName: "keyboard.fill")
                    .font(.system(size: 24, weight: .bold))
                    .foregroundStyle(VicePalette.magenta)
            }
            VStack(alignment: .leading, spacing: 4) {
                Text("Keyboard & Mouse Controls")
                    .font(.system(size: 20, weight: .bold, design: .rounded))
                    .foregroundStyle(.white)
                Text("Controllers are detected automatically and work alongside these. Click + to bind a key (press it) or a mouse button; × removes one. Changes apply the next time the game starts.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.white.opacity(0.70))
            }
            Spacer()
            Button("Reset All") {
                stopListening()
                appState.setEnvValue("", for: KeyBindings.mapKey)
            }
            .buttonStyle(.bordered)
            .disabled((appState.config.envValues[KeyBindings.mapKey] ?? "").isEmpty)
        }
        .padding(18)
        .glassCard(cornerRadius: 20, tintOpacity: 0.28)
    }

    private var mouseCard: some View {
        let lookOn = (appState.config.envValues[KeyBindings.mouseLookKey] ?? "1") != "0"
        let sens = Double(appState.config.envValues[KeyBindings.sensitivityKey] ?? "1") ?? 1.0
        let inverted = appState.config.envValues[KeyBindings.invertKey] == "1"
        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Label("Mouse Look", systemImage: "computermouse.fill")
                    .font(.system(size: 14, weight: .bold, design: .rounded))
                    .foregroundStyle(VicePalette.cyan)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { lookOn },
                    set: { appState.setEnvValue($0 ? "1" : "0", for: KeyBindings.mouseLookKey) }
                ))
                .toggleStyle(.switch)
                .labelsHidden()
            }
            Text("The mouse moves the camera while the game window is in front. The release keys or Cmd-Tab give the pointer back; only a click inside the game takes it again (not a click on the title bar or a resize).")
                .font(.system(size: 12))
                .foregroundStyle(.white.opacity(0.68))
            releaseRow
            HStack(spacing: 12) {
                Text("Sensitivity")
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(.white)
                    .frame(width: 90, alignment: .leading)
                Slider(
                    value: Binding(
                        get: { sens },
                        set: { appState.setEnvValue(String(format: "%.2f", $0), for: KeyBindings.sensitivityKey) }
                    ),
                    in: 0.25...4.0,
                    step: 0.05
                )
                Text(String(format: "%.2f×", sens))
                    .font(.system(size: 12, weight: .bold, design: .monospaced))
                    .foregroundStyle(VicePalette.amber)
                    .frame(width: 54, alignment: .trailing)
                Button("1×") { appState.setEnvValue("1", for: KeyBindings.sensitivityKey) }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
            }
            .disabled(!lookOn)
            HStack {
                Text("Invert vertical look")
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(.white)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { inverted },
                    set: { appState.setEnvValue($0 ? "1" : "0", for: KeyBindings.invertKey) }
                ))
                .toggleStyle(.switch)
                .labelsHidden()
            }
            .disabled(!lookOn)
        }
        .padding(18)
        .glassCard(cornerRadius: 20, tintOpacity: 0.25)
    }

    /// The keys that free the pointer: shown as a chip; Record takes the next combo pressed
    /// (modifiers alone, such as Control + Option, end when they are let go; a key with
    /// modifiers ends on the key; Esc alone cancels).
    private var releaseRow: some View {
        let spec = appState.config.envValues[KeyBindings.releaseKey] ?? ""
        return HStack(spacing: 12) {
            Text("Release Mouse")
                .font(.system(size: 12.5, weight: .semibold))
                .foregroundStyle(.white)
                .frame(width: 90, alignment: .leading)
            if recordingRelease {
                Text(releasePeak.isEmpty ? "Press the keys…" : Self.comboNames(releasePeak, key: nil).map { KeyBindings.displayCombo($0) }.joined())
                    .font(.system(size: 12, weight: .bold))
                    .foregroundStyle(VicePalette.amber)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(RoundedRectangle(cornerRadius: 8).strokeBorder(VicePalette.amber.opacity(0.6), lineWidth: 1))
                Button("Cancel") { stopRecordingRelease() }
                    .buttonStyle(.borderless)
                    .controlSize(.small)
            } else {
                Text(KeyBindings.displayCombo(spec))
                    .font(.system(size: 12, weight: .bold, design: .monospaced))
                    .foregroundStyle(.white)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(RoundedRectangle(cornerRadius: 8).fill(VicePalette.cyan.opacity(0.18)))
                Button("Record") { startRecordingRelease() }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                Button("Off") { appState.setEnvValue("off", for: KeyBindings.releaseKey) }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .disabled(spec.lowercased() == "off")
            }
            Spacer()
            if !spec.isEmpty && !recordingRelease {
                Button("Default") { appState.setEnvValue("", for: KeyBindings.releaseKey) }
                    .buttonStyle(.borderless)
                    .font(.system(size: 11.5))
                    .foregroundStyle(VicePalette.amber)
            }
        }
    }

    /// The combo's names in the runtime's order: Ctrl, Alt, Shift, Cmd, then the key; joined by `+`.
    private static func comboNames(_ mods: NSEvent.ModifierFlags, key: String?) -> [String] {
        var parts: [String] = []
        if mods.contains(.control) { parts.append("Ctrl") }
        if mods.contains(.option) { parts.append("Alt") }
        if mods.contains(.shift) { parts.append("Shift") }
        if mods.contains(.command) { parts.append("Cmd") }
        if let key { parts.append(key) }
        return [parts.joined(separator: "+")]
    }

    private func startRecordingRelease() {
        stopListening()
        stopRecordingRelease()
        recordingRelease = true
        releasePeak = []
        releaseMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { event in
            guard recordingRelease else { return event }
            let mods = event.modifierFlags.intersection([.control, .option, .shift, .command])
            if event.type == .flagsChanged {
                if mods.isEmpty {
                    // All let go: modifiers alone make the combo.
                    if !releasePeak.isEmpty {
                        finishRecordingRelease(Self.comboNames(releasePeak, key: nil)[0])
                    }
                } else {
                    releasePeak.formUnion(mods)
                }
                return nil
            }
            if event.keyCode == 0x35 && mods.isEmpty {
                stopRecordingRelease()
                return nil
            }
            if let name = KeyBindings.name(forKeyCode: event.keyCode) {
                finishRecordingRelease(Self.comboNames(mods, key: name)[0])
            }
            return nil
        }
    }

    private func finishRecordingRelease(_ spec: String) {
        appState.setEnvValue(spec == KeyBindings.releaseDefault ? "" : spec, for: KeyBindings.releaseKey)
        stopRecordingRelease()
    }

    private func stopRecordingRelease() {
        if let releaseMonitor {
            NSEvent.removeMonitor(releaseMonitor)
        }
        releaseMonitor = nil
        recordingRelease = false
        releasePeak = []
    }

    private func row(_ control: PadControl) -> some View {
        let keys = map[control.id] ?? control.defaults
        let changed = keys != control.defaults
        return HStack(alignment: .center, spacing: 12) {
            PillBadge(text: control.pad, color: VicePalette.magenta)
                .frame(width: 64, alignment: .leading)
            Text(control.action)
                .font(.system(size: 12.5, weight: .semibold))
                .foregroundStyle(.white)
                .frame(width: 160, alignment: .leading)
            FlowLayout(spacing: 6) {
                ForEach(keys, id: \.self) { key in
                    keyChip(key, others: others(using: key, besides: control.id)) {
                        set(control, keys.filter { $0 != key })
                    }
                }
                if listening == control.id {
                    listeningChip(control, keys)
                } else {
                    Button {
                        startListening(control)
                    } label: {
                        Image(systemName: "plus")
                            .font(.system(size: 11, weight: .bold))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
            }
            Spacer(minLength: 0)
            if changed {
                Button("Default") { set(control, control.defaults) }
                    .buttonStyle(.borderless)
                    .font(.system(size: 11.5))
                    .foregroundStyle(VicePalette.amber)
            }
        }
    }

    private func keyChip(_ key: String, others: [String], remove: @escaping () -> Void) -> some View {
        HStack(spacing: 5) {
            Text(KeyBindings.display(key))
                .font(.system(size: 12, weight: .bold, design: .monospaced))
                .foregroundStyle(.white)
            if !others.isEmpty {
                Text("also \(others.joined(separator: ", "))")
                    .font(.system(size: 10))
                    .foregroundStyle(.white.opacity(0.55))
            }
            Button(action: remove) {
                Image(systemName: "xmark")
                    .font(.system(size: 9, weight: .bold))
                    .foregroundStyle(.white.opacity(0.7))
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(RoundedRectangle(cornerRadius: 8).fill(VicePalette.cyan.opacity(0.18)))
    }

    private func listeningChip(_ control: PadControl, _ keys: [String]) -> some View {
        HStack(spacing: 6) {
            Text("Press a key…")
                .font(.system(size: 12, weight: .bold))
                .foregroundStyle(VicePalette.amber)
            ForEach(["Mouse1", "Mouse2", "Mouse3"], id: \.self) { button in
                Button(KeyBindings.display(button)) {
                    add(button, to: control)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
            }
            Button("Cancel") { stopListening() }
                .buttonStyle(.borderless)
                .controlSize(.small)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .background(RoundedRectangle(cornerRadius: 8).strokeBorder(VicePalette.amber.opacity(0.6), lineWidth: 1))
    }

    /// The other controls a key also drives (the runtime allows it; shown so it is not a surprise).
    private func others(using key: String, besides id: String) -> [String] {
        let current = map
        return KeyBindings.all.filter { $0.id != id && (current[$0.id] ?? $0.defaults).contains(key) }.map(\.pad)
    }

    private func set(_ control: PadControl, _ keys: [String]) {
        var current = map
        current[control.id] = keys
        appState.setEnvValue(KeyBindings.serialize(current), for: KeyBindings.mapKey)
    }

    private func add(_ key: String, to control: PadControl) {
        let keys = map[control.id] ?? control.defaults
        if !keys.contains(key) {
            set(control, keys + [key])
        }
        stopListening()
    }

    private func startListening(_ control: PadControl) {
        stopListening()
        stopRecordingRelease()
        listening = control.id
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { event in
            guard listening == control.id else { return event }
            // A modifier counts when it goes down, not when it comes up.
            if event.type == .flagsChanged {
                let down = event.modifierFlags.intersection([.shift, .control, .option, .capsLock])
                if down.isEmpty && event.keyCode != 0x39 { return nil }
            }
            if let name = KeyBindings.name(forKeyCode: event.keyCode) {
                add(name, to: control)
            }
            return nil
        }
    }

    private func stopListening() {
        if let monitor {
            NSEvent.removeMonitor(monitor)
        }
        monitor = nil
        listening = nil
    }
}
