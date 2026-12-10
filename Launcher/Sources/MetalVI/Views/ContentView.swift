import SwiftUI
import AppKit

/// The launcher's one window: a translucent card that reads top to bottom — this Mac,
/// the game folder, how to play, Play — with the less common switches and tools folded
/// away underneath.
struct ContentView: View {
    @EnvironmentObject var appState: AppState
    @ViewState private var advancedOpen = false

    var body: some View {
        ZStack {
            VisualEffectBackdrop(material: .underWindowBackground, blendingMode: .behindWindow)
                .ignoresSafeArea()
            LinearGradient(
                colors: [VicePalette.deepNight.opacity(0.85), Color.black.opacity(0.92)],
                startPoint: .top,
                endPoint: .bottom
            )
            .ignoresSafeArea()

            ScrollView {
                VStack(alignment: .leading, spacing: 22) {
                    HeaderView()
                    StatusPill()
                    StepSection(number: 1, title: "Game folder", hint: "The folder that holds game_scarlett_master.exe.") {
                        FolderRow()
                    }
                    StepSection(number: 2, title: "How should it play?", hint: "Pick one. You can change it before every start.") {
                        ModeCards()
                    }
                    PlayBar()
                    AdvancedDrawer(isOpen: $advancedOpen)
                }
                .padding(28)
                .background(
                    RoundedRectangle(cornerRadius: 26, style: .continuous)
                        .fill(.ultraThinMaterial)
                        .overlay(
                            RoundedRectangle(cornerRadius: 26, style: .continuous)
                                .fill(Color.black.opacity(0.30))
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 26, style: .continuous)
                                .strokeBorder(Color.white.opacity(0.10), lineWidth: 1)
                        )
                )
                .padding(.horizontal, 22)
                .padding(.top, 34)
                .padding(.bottom, 22)
                .frame(maxWidth: 780)
                .frame(maxWidth: .infinity)
            }
            .scrollIndicators(.never)

            if let banner = appState.statusBanner {
                BannerView(banner: banner)
                    .transition(.move(edge: .top).combined(with: .opacity))
                    .zIndex(3)
            }

            // The game starting, the shader warm-up and its question, a data move.
            ActivityOverlays()
                .zIndex(2)
        }
        .frame(minWidth: 640, minHeight: 600)
        .animation(.easeOut(duration: 0.2), value: appState.statusBanner)
    }
}

// MARK: - Header

private struct HeaderView: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Capsule()
                .fill(VicePalette.accentGradient)
                .frame(width: 44, height: 4)
            Text("Vice Silicon")
                .font(.system(size: 26, weight: .bold, design: .rounded))
                .foregroundStyle(.white)
            Text("Runs the game natively on this Mac with Metal. Choose the folder, pick a mode, press Play.")
                .font(.system(size: 13))
                .foregroundStyle(.white.opacity(0.62))
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

// MARK: - This Mac

private struct StatusPill: View {
    @EnvironmentObject var appState: AppState

    private var text: String {
        let memory = MacInfo.memoryGB > 0 ? "\(MacInfo.memoryGB) GB Unified Memory" : "Unified Memory unknown"
        let state: String
        if appState.isAutoConfigured {
            state = "Auto-Configured"
        } else if let mode = appState.config.playMode {
            state = "\(mode.title) chosen"
        } else {
            state = "Custom settings"
        }
        return "\(MacInfo.chipName) · \(memory) — \(state)"
    }

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "cpu")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(VicePalette.cyan)
            Text(text)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(.white.opacity(0.85))
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        .background(Capsule().fill(Color.white.opacity(0.07)))
        .overlay(Capsule().strokeBorder(Color.white.opacity(0.10), lineWidth: 1))
        .help("Read from this Mac (machdep.cpu.brand_string, hw.memsize). \"Auto-Configured\" means the selected mode is the one suggested for this much memory.")
    }
}

// MARK: - Sections

private struct StepSection<Content: View>: View {
    let number: Int
    let title: String
    let hint: String
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text("\(number)")
                    .font(.system(size: 11, weight: .bold, design: .rounded))
                    .foregroundStyle(.black)
                    .frame(width: 18, height: 18)
                    .background(Circle().fill(Color.white.opacity(0.85)))
                Text(title)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(.white)
                Text(hint)
                    .font(.system(size: 12))
                    .foregroundStyle(.white.opacity(0.5))
                    .lineLimit(1)
            }
            content
        }
    }
}

// MARK: - Game folder

private struct FolderRow: View {
    @EnvironmentObject var appState: AppState

    private var missingParts: [RomCheckItem] {
        appState.validationReport?.items.filter { $0.required && $0.severity == .missing && $0.id != "exe" } ?? []
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 10) {
                Image(systemName: "folder.fill")
                    .foregroundStyle(.white.opacity(0.55))
                Text(appState.config.dumpFolderPath ?? "No folder chosen yet")
                    .font(.system(size: 12, design: .monospaced))
                    .foregroundStyle(.white.opacity(appState.config.dumpFolderPath == nil ? 0.45 : 0.85))
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 8)
                if appState.isValidating {
                    ProgressView().controlSize(.small)
                } else if appState.config.dumpFolderPath != nil {
                    Image(systemName: appState.gameFolderIsValid ? "checkmark.circle.fill" : "xmark.circle.fill")
                        .font(.system(size: 16))
                        .foregroundStyle(appState.gameFolderIsValid ? VicePalette.emerald : VicePalette.crimson)
                        .help(appState.gameFolderIsValid ? "game_scarlett_master.exe found." : "game_scarlett_master.exe is not in this folder.")
                }
                Button("Choose Folder…") { appState.pickDumpFolderWithPanel() }
                    .controlSize(.regular)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color.white.opacity(0.05)))

            if appState.config.dumpFolderPath != nil, !appState.isValidating {
                if !appState.gameFolderIsValid {
                    note("game_scarlett_master.exe is not in this folder. Choose the folder that contains it.", color: VicePalette.crimson)
                } else if !missingParts.isEmpty {
                    note("The program is there, but parts of the game are missing (\(missingParts.map(\.label).joined(separator: ", "))). It may stop while loading.", color: VicePalette.amber)
                }
            }
        }
    }

    private func note(_ text: String, color: Color) -> some View {
        Label(text, systemImage: "exclamationmark.triangle.fill")
            .font(.system(size: 11.5))
            .foregroundStyle(color.opacity(0.9))
            .fixedSize(horizontal: false, vertical: true)
    }
}

// MARK: - Modes

private struct ModeCards: View {
    @EnvironmentObject var appState: AppState

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            ForEach(PlayMode.allCases) { mode in
                ModeCard(
                    mode: mode,
                    isSelected: appState.config.playMode == mode,
                    isSuggested: mode == PlayMode.recommendedForThisMac
                ) {
                    appState.selectPlayMode(mode)
                }
            }
        }
        .disabled(appState.gameIsRunning)
    }
}

private struct ModeCard: View {
    let mode: PlayMode
    let isSelected: Bool
    let isSuggested: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Image(systemName: mode.icon)
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(isSelected ? VicePalette.cyan : .white.opacity(0.6))
                    Spacer()
                    Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                        .foregroundStyle(isSelected ? VicePalette.cyan : .white.opacity(0.25))
                }
                Text(mode.title)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(.white)
                Text(mode.tag)
                    .font(.system(size: 10.5, weight: .semibold))
                    .foregroundStyle(isSuggested ? VicePalette.emerald : .white.opacity(0.55))
                Text(mode.summary)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.white.opacity(0.65))
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
            .padding(14)
            .frame(maxWidth: .infinity, minHeight: 168, alignment: .topLeading)
            .background(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(Color.white.opacity(isSelected ? 0.10 : 0.04))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .strokeBorder(isSelected ? VicePalette.cyan.opacity(0.7) : Color.white.opacity(0.08), lineWidth: isSelected ? 1.5 : 1)
            )
            .contentShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(mode.title), \(mode.tag)")
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

// MARK: - Play

private struct PlayBar: View {
    @EnvironmentObject var appState: AppState

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if appState.gameIsRunning {
                HStack(spacing: 12) {
                    HStack(spacing: 10) {
                        ProgressView().controlSize(.small).tint(.white)
                        Text("Running…")
                            .font(.system(size: 17, weight: .semibold))
                    }
                    .foregroundStyle(.white)
                    .frame(maxWidth: .infinity, minHeight: 52)
                    .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color.white.opacity(0.08)))

                    Button {
                        appState.stopGame()
                    } label: {
                        Label("Stop", systemImage: "stop.fill")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundStyle(.white)
                            .frame(width: 120, height: 52)
                            .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(VicePalette.crimson.opacity(0.85)))
                    }
                    .buttonStyle(.plain)
                    .keyboardShortcut(".", modifiers: .command)
                }
                Text("The game is in its own window. Stop closes it; unsaved progress is lost.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(.white.opacity(0.5))
            } else {
                let sizeProblem = appState.renderSizeProblem
                let ready = appState.gameFolderIsValid && !appState.isValidating && sizeProblem == nil
                // (Nothing covers the window: the overlays' own buttons take Return then.)
                let uncovered = appState.launchStage == nil && appState.warmup == nil && !appState.showWarmupPrompt
                    && appState.warmupSummary == nil && appState.dataMoveText == nil
                Button {
                    appState.playTapped()
                } label: {
                    Label("Play", systemImage: "play.fill")
                        .font(.system(size: 19, weight: .bold))
                        .foregroundStyle(.white)
                        .frame(maxWidth: .infinity, minHeight: 56)
                        .background(
                            RoundedRectangle(cornerRadius: 16, style: .continuous)
                                .fill(VicePalette.playGradient)
                                .opacity(ready ? 1 : 0.3)
                        )
                }
                .buttonStyle(.plain)
                .disabled(!ready || !uncovered)
                .keyboardShortcut(.return, modifiers: .command)
                if let sizeProblem, appState.gameFolderIsValid {
                    Label(sizeProblem, systemImage: "exclamationmark.triangle.fill")
                        .font(.system(size: 11.5))
                        .foregroundStyle(VicePalette.amber.opacity(0.9))
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    Text(ready
                         ? "Starts the game in its own window with the mode above (⌘Return)."
                         : "Choose the game folder first.")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.white.opacity(0.5))
                }
            }
        }
    }
}

// MARK: - Advanced & Tools

private struct AdvancedDrawer: View {
    @EnvironmentObject var appState: AppState
    @Binding var isOpen: Bool
    @ViewState private var confirmReset = false

    private var rtBinding: Binding<Bool> {
        Binding(
            get: { appState.envValue(for: "XH_GPU_RT") == "metal" },
            set: { appState.setEnvValue($0 ? "metal" : "off", for: "XH_GPU_RT") }
        )
    }

    private var pinBinding: Binding<Double> {
        Binding(
            get: { min(max(Double(appState.envValue(for: "XH_MEM_PIN_MAX_MB")) ?? Double(MemoryDefaults.pinMaxMB) ?? 7500, 6000), 12000) },
            set: { appState.setEnvValue(String(Int($0)), for: "XH_MEM_PIN_MAX_MB") }
        )
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Button {
                withAnimation(.easeInOut(duration: 0.18)) { isOpen.toggle() }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 11, weight: .bold))
                        .rotationEffect(.degrees(isOpen ? 90 : 0))
                    Text("Advanced & Tools")
                        .font(.system(size: 13, weight: .semibold))
                    Text("Optional. The defaults are fine for most people.")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.white.opacity(0.45))
                }
                .foregroundStyle(.white.opacity(0.85))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if isOpen {
                VStack(alignment: .leading, spacing: 16) {
                    ReplayBenchmarkControls()

                    SettingRow(
                        title: "Native Metal Ray Tracing",
                        detail: "On: the game's ray-traced effects run on the Mac's own Metal ray tracing. Off: a simple stand-in is drawn instead."
                    ) {
                        Toggle("", isOn: rtBinding).toggleStyle(.switch).labelsHidden()
                    }

                    SettingRow(
                        title: "Debug view",
                        detail: "Lit is the normal picture; Solid shows plain grey surfaces, Wire shows only outlines (and turns off ray tracing and MetalFX)."
                    ) {
                        Picker("", selection: $appState.config.renderMode) {
                            Text("Lit").tag(RenderMode.lit)
                            Text("Solid").tag(RenderMode.solid)
                            Text("Wire").tag(RenderMode.wire)
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                        .frame(width: 190)
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        SettingRow(
                            title: "Memory Limit Guard",
                            detail: "How much of the game's memory may be locked in RAM to avoid stalls; higher leaves less for macOS and other apps. Choosing a mode resets it to that mode's value."
                        ) {
                            Text("\(appState.envValue(for: "XH_MEM_PIN_MAX_MB")) MB")
                                .font(.system(size: 12, weight: .semibold, design: .monospaced))
                                .foregroundStyle(.white.opacity(0.85))
                        }
                        Slider(value: pinBinding, in: 6000...12000, step: 250) {
                            EmptyView()
                        } minimumValueLabel: {
                            Text("6000").font(.system(size: 10)).foregroundStyle(.white.opacity(0.45))
                        } maximumValueLabel: {
                            Text("12000").font(.system(size: 10)).foregroundStyle(.white.opacity(0.45))
                        }
                    }

                    if let note = appState.kernelSetNote {
                        Label {
                            Text("Hand-written Metal kernels are left out: this Mac's Metal refuses them (\(note)). Their programs run as the runtime's own translations instead.")
                        } icon: {
                            Image(systemName: "info.circle")
                        }
                        .font(.system(size: 11.5))
                        .foregroundStyle(VicePalette.amber.opacity(0.9))
                        .fixedSize(horizontal: false, vertical: true)
                    }

                    Divider().overlay(Color.white.opacity(0.08))

                    SettingRow(
                        title: "Export Diagnostic Report",
                        detail: "Zips the latest logs and settings with your name and home folder replaced by placeholders, then shows the zip in Finder."
                    ) {
                        Button(appState.isCollecting ? "Exporting…" : "Export…") { appState.exportDiagnosticReport() }
                            .disabled(appState.isCollecting)
                    }

                    SettingRow(
                        title: "Reset Shader Cache",
                        detail: "Moves the prepared Metal shaders to the Trash; the game compiles them again, so the next start is slower."
                    ) {
                        Button("Reset…") { confirmReset = true }
                            .disabled(appState.gameIsRunning || appState.isLaunching)
                    }
                }
                .padding(16)
                .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color.white.opacity(0.04)))
                .disabled(appState.gameIsRunning)
                .transition(.opacity.combined(with: .move(edge: .top)))
            }
        }
        .alert("Reset the shader cache?", isPresented: $confirmReset) {
            Button("Move to Trash", role: .destructive) { appState.resetShaderCache() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Everything in \(MetalVIData.display(MetalVIData.shaderCacheURL)) goes to the Trash. The game then compiles its shaders again as it needs them, which makes the next starts slower.")
        }
    }
}

private struct SettingRow<Control: View>: View {
    let title: String
    let detail: String
    @ViewBuilder let control: Control

    var body: some View {
        HStack(alignment: .center, spacing: 16) {
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(.white)
                Text(detail)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.white.opacity(0.55))
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 12)
            control
        }
    }
}

// MARK: - Messages

private struct BannerView: View {
    @EnvironmentObject var appState: AppState
    let banner: AppState.StatusBanner

    var body: some View {
        VStack {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: banner.isError ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                    .foregroundStyle(banner.isError ? VicePalette.crimson : VicePalette.emerald)
                VStack(alignment: .leading, spacing: 2) {
                    Text(banner.title)
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(.white)
                    Text(banner.detail)
                        .font(.system(size: 11.5))
                        .foregroundStyle(.white.opacity(0.7))
                        .lineLimit(3)
                }
                Spacer(minLength: 8)
                Button {
                    appState.statusBanner = nil
                } label: {
                    Image(systemName: "xmark").font(.system(size: 10, weight: .bold))
                }
                .buttonStyle(.plain)
                .foregroundStyle(.white.opacity(0.6))
            }
            .padding(14)
            .frame(maxWidth: 520)
            .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(.ultraThinMaterial))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Color.white.opacity(0.12), lineWidth: 1))
            .padding(.top, 14)
            Spacer()
        }
    }
}


private struct ReplayBenchmarkControls: View {
    @EnvironmentObject var appState: AppState
    @State private var baseline: URL?
    @State private var testCase: BenchmarkLaunch.Case = .rtOff
    @State private var seconds = 60
    @State private var keys = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Lighting & Performance Replay").font(.headline)
            Text("Uses a copy of a baseline save and keeps the same input and resolution across lighting modes.")
                .font(.caption)
            HStack {
                Button("Choose Baseline Save Folder…") {
                    let picker = NSOpenPanel()
                    picker.canChooseDirectories = true
                    picker.canChooseFiles = false
                    if picker.runModal() == .OK { baseline = picker.url }
                }
                if let baseline { Text(baseline.lastPathComponent).lineLimit(1) }
            }
            Picker("Lighting", selection: $testCase) {
                Text("RT Off").tag(BenchmarkLaunch.Case.rtOff)
                Text("RT Off, Spatial MetalFX").tag(BenchmarkLaunch.Case.rtOffSpatial)
                Text("RT Off, Ambient Off").tag(BenchmarkLaunch.Case.rtOffNoAmbient)
                Text("RT Shadows").tag(BenchmarkLaunch.Case.shadows)
                Text("Full Metal RT").tag(BenchmarkLaunch.Case.fullRT)
            }
            TextField("Replay input (XH_KEYS)", text: $keys)
            Stepper("Duration: \(seconds) s", value: $seconds, in: 1...BenchmarkLaunch.longest)
            Button("Run Replay") {
                guard let baseline else { return }
                let run = URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true)
                    .appendingPathComponent("Library/Application Support/Vice Silicon/Benchmarks", isDirectory: true)
                    .appendingPathComponent(UUID().uuidString, isDirectory: true)
                appState.launchGame(benchmark: BenchmarkLaunch(
                    testCase: testCase, baselineState: baseline, runDirectory: run, keys: keys, seconds: seconds
                ))
            }
            .disabled(baseline == nil || keys.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                      || appState.validationReport?.isPlayable != true || appState.config.renderMode != .lit
                      || appState.isLaunching || appState.gameIsRunning || appState.warmup != nil
                      || appState.dataMoveText != nil)
        }
    }
}
