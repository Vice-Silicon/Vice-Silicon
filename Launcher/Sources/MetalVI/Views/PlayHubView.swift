import SwiftUI
import AppKit

struct PlayHubView: View {
    @EnvironmentObject var appState: AppState
    @ViewState private var showCLIPopover = false

    private var canPlay: Bool {
        appState.validationReport?.isPlayable == true && !appState.isLaunching
            && appState.warmup == nil && appState.dataMoveText == nil
    }

    private var playButtonTitle: String {
        switch appState.launchStage {
        case .preparing: return "GETTING READY…"
        case .starting: return "STARTING…"
        case .opening: return "OPENING WINDOW…"
        case .shown: return "RUNNING"
        case nil: return appState.isLaunching ? "LAUNCHING…" : "PLAY GAME"
        }
    }

    private var shaderPillText: String {
        switch appState.shaderState {
        case .prepared(let date):
            return "Shaders prepared \(date.formatted(date: .abbreviated, time: .omitted))"
        case .partly(let date):
            return "Shaders partly prepared \(date.formatted(date: .abbreviated, time: .omitted))"
        case .otherRuntime:
            return "Shaders need preparing for this version"
        case .notPrepared:
            return "Shaders not prepared yet"
        }
    }

    private var shadersPrepared: Bool { appState.shaderState.isPrepared }

    private var activeWorktreeLabel: String {
        let bundled = BundledRuntime.inspect()
        let stamp = bundled.buildStamp?.components(separatedBy: " ").first ?? "native/metal"
        guard let bin = appState.config.xhostBinaryPath else { return stamp }
        if bin == bundled.xhostPath {
            return stamp
        }
        if let match = appState.validationReport?.detectedBinaries.first(where: { $0.path == bin }) {
            return "\(match.worktree) (\(match.profile))"
        }
        return URL(fileURLWithPath: bin).lastPathComponent
    }

    var body: some View {
        ScrollView {
            VStack(spacing: 18) {
                heroCard
                quickGraphicsGrid
                launchDockCard
                footerUtilitiesStrip
            }
            .padding(22)
        }
    }

    // MARK: - Hero Banner
    private var heroCard: some View {
        ZStack(alignment: .bottomLeading) {
            // Artwork backdrop
            GeometryReader { geo in
                if let splash = appState.splashImage {
                    Image(nsImage: splash)
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                        .frame(width: geo.size.width, height: geo.size.height)
                        .clipped()
                } else {
                    LinearGradient(
                        colors: [
                            Color(red: 0.24, green: 0.08, blue: 0.28),
                            Color(red: 0.08, green: 0.14, blue: 0.30),
                            Color(red: 0.18, green: 0.09, blue: 0.22)
                        ],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )
                }
            }

            // Frosted gradient scrim for top pills & bottom title legibility
            LinearGradient(
                colors: [
                    Color.black.opacity(0.50),
                    Color.black.opacity(0.10),
                    Color.black.opacity(0.30),
                    Color.black.opacity(0.86)
                ],
                startPoint: .top,
                endPoint: .bottom
            )

            // Top status bar inside hero
            VStack {
                HStack(spacing: 8) {
                    Button {
                        appState.showOnboarding = true
                    } label: {
                        if let report = appState.validationReport {
                            PillBadge(
                                text: report.isPlayable
                                    ? "ROM Verified • \(report.formattedTotalSize)"
                                    : "ROM Incomplete (\(report.missingRequiredCount) missing)",
                                color: report.isPlayable ? VicePalette.emerald : VicePalette.crimson,
                                icon: report.isPlayable ? "checkmark.shield.fill" : "exclamationmark.triangle.fill"
                            )
                        } else {
                            PillBadge(text: "Select Dump ROM", color: VicePalette.amber, icon: "folder.badge.questionmark")
                        }
                    }
                    .buttonStyle(.plain)

                    PillBadge(text: activeWorktreeLabel, color: VicePalette.cyan, icon: "cpu")

                    Spacer()

                    if appState.config.brotherLockEnabled {
                        PillBadge(text: "Advanced Locked", color: VicePalette.amber, icon: "lock.fill")
                    }

                    if let presetName = appState.activePresetName {
                        PillBadge(text: presetName, color: VicePalette.emerald, icon: "laptopcomputer")
                    } else if appState.modifiedEnvCount > 0 {
                        Button {
                            appState.resetAllToRecommended()
                        } label: {
                            PillBadge(
                                text: "\(appState.modifiedEnvCount) Custom • Reset to M4 Air 16GB",
                                color: VicePalette.magenta,
                                icon: "arrow.counterclockwise"
                            )
                        }
                        .buttonStyle(.plain)
                        .help("Restore all settings to the M4 Air 16GB preset")
                    } else {
                        PillBadge(text: "M4 Air 16GB", color: VicePalette.emerald, icon: "laptopcomputer")
                    }
                }
                .padding(16)
                Spacer()
            }

            // Bottom Title + Logo badge
            HStack(alignment: .bottom, spacing: 16) {
                if let logo = appState.logoImage {
                    Image(nsImage: logo)
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                        .frame(width: 74, height: 74)
                        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: 16, style: .continuous)
                                .strokeBorder(Color.white.opacity(0.45), lineWidth: 1.2)
                        )
                        .shadow(color: .black.opacity(0.45), radius: 12, y: 4)
                } else {
                    ZStack {
                        RoundedRectangle(cornerRadius: 16, style: .continuous)
                            .fill(VicePalette.accentGradient)
                            .frame(width: 74, height: 74)
                        Text("VI")
                            .font(.system(size: 32, weight: .black, design: .rounded))
                            .foregroundStyle(.white)
                    }
                }

                VStack(alignment: .leading, spacing: 4) {
                    Text(appState.validationReport?.gameTitle ?? "Grand Theft Auto VI")
                        .font(.system(size: 28, weight: .heavy, design: .rounded))
                        .foregroundStyle(.white)
                        .shadow(color: .black.opacity(0.5), radius: 8, y: 2)

                    HStack(spacing: 10) {
                        Text(appState.validationReport?.gameVersion ?? "Scarlett • Apple Silicon Metal")
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(.white.opacity(0.82))

                        Text("•")
                            .foregroundStyle(.white.opacity(0.45))

                        Text(appState.config.renderMode.oneLiner)
                            .font(.system(size: 12))
                            .foregroundStyle(.white.opacity(0.72))
                            .lineLimit(1)
                    }
                }

                Spacer()
            }
            .padding(18)
        }
        .frame(height: 235)
        .clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 22, style: .continuous)
                .strokeBorder(VicePalette.glassRimGradient, lineWidth: 1.2)
        )
        .shadow(color: .black.opacity(0.35), radius: 22, y: 10)
    }

    // MARK: - Quick Graphics Bar
    private var quickGraphicsGrid: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Label("Quick Graphics & Engine", systemImage: "sparkles.tv.fill")
                    .font(.system(size: 13, weight: .bold, design: .rounded))
                    .foregroundStyle(.white.opacity(0.88))
                Spacer()
                Button {
                    appState.selectedTab = .settings
                } label: {
                    HStack(spacing: 4) {
                        Text("All \(EnvCatalog.all.count) Environment Variables")
                        Image(systemName: "chevron.right")
                    }
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(VicePalette.cyan)
                }
                .buttonStyle(.plain)
            }

            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 12), count: 3), spacing: 12) {
                // 1. Screen resolution: the size of the game's picture
                quickTile(
                    title: "Screen Resolution",
                    icon: "display",
                    accent: VicePalette.cyan,
                    rec: "Rec: Automatic",
                    modified: appState.isModified("XH_TITLE_OUTPUT")
                ) {
                    Picker("", selection: binding(for: "XH_TITLE_OUTPUT")) {
                        ForEach(DisplayInfo.outputOptions(including: appState.envValue(for: "XH_TITLE_OUTPUT"))) { option in
                            Text(option.label).tag(option.value)
                        }
                    }
                    .labelsHidden()
                    .pickerStyle(.menu)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }

                // 2. Window or full screen
                quickTile(
                    title: "Window Mode",
                    icon: "macwindow",
                    accent: VicePalette.magenta,
                    rec: "Rec: Window",
                    modified: appState.isModified("XH_WINDOW_MODE")
                ) {
                    Picker("", selection: binding(for: "XH_WINDOW_MODE")) {
                        Text("Window").tag("window")
                        Text("Full Screen").tag("fullscreen")
                    }
                    .labelsHidden()
                    .pickerStyle(.menu)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }

                // 3. Render scale: the size rendered inside, as a share of the screen resolution
                quickTile(
                    title: "Render Scale",
                    icon: "aspectratio",
                    accent: VicePalette.cyan,
                    rec: upscalerIsNative ? "Upscaler off: native" : "M4 Air: 44%",
                    modified: appState.isModified("XH_TITLE_RENDER_SCALE")
                ) {
                    Picker("", selection: binding(for: "XH_TITLE_RENDER_SCALE")) {
                        ForEach(renderScaleChoices, id: \.value) { choice in
                            Text(choice.label).tag(choice.value)
                        }
                    }
                    .labelsHidden()
                    .pickerStyle(.menu)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .disabled(upscalerIsNative)
                    .opacity(upscalerIsNative ? 0.5 : 1.0)
                }

                // 2. Texture Resolution
                quickTile(
                    title: "Textures",
                    icon: "square.grid.3x3.topleft.filled",
                    accent: VicePalette.magenta,
                    rec: "Rec: 256x",
                    modified: appState.isModified("XH_GPU_TEXTURE_MAX")
                ) {
                    Picker("", selection: binding(for: "XH_GPU_TEXTURE_MAX")) {
                        Text("64x").tag("64")
                        Text("128x").tag("128")
                        Text("256x").tag("256")
                        Text("512x").tag("512")
                        Text("1024x").tag("1024")
                        Text("2048x").tag("2048")
                        Text("Uncapped").tag("")
                    }
                    .labelsHidden()
                    .pickerStyle(.menu)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }

                // 3. Render Mode
                quickTile(
                    title: "Render View",
                    icon: appState.config.renderMode.icon,
                    accent: .white,
                    rec: "Rec: Lit",
                    modified: appState.config.renderMode != .lit
                ) {
                    Picker("", selection: $appState.config.renderMode) {
                        ForEach(RenderMode.allCases) { mode in
                            Text(mode.label).tag(mode)
                        }
                    }
                    .labelsHidden()
                    .pickerStyle(.menu)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }

                // 4. Ray Tracing
                let rtOn = appState.envValue(for: "XH_GPU_RT") == "metal"
                quickTile(
                    title: "Ray Tracing",
                    icon: "rays",
                    accent: VicePalette.amber,
                    rec: "Rec: Metal",
                    modified: appState.isModified("XH_GPU_RT")
                ) {
                    Toggle(isOn: Binding(
                        get: { rtOn },
                        set: { appState.setEnvValue($0 ? "metal" : "off", for: "XH_GPU_RT") }
                    )) {
                        Text(rtOn ? "Metal RT" : "Off")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(rtOn ? .white : .white.opacity(0.6))
                    }
                    .toggleStyle(.switch)
                    .controlSize(.small)
                }

                // 5. MetalFX Upscaler
                let mfxOn = appState.envValue(for: "XH_GPU_UPSCALER") == "metalfx"
                quickTile(
                    title: "MetalFX Upscaler",
                    icon: "wand.and.rays",
                    accent: VicePalette.emerald,
                    rec: "Rec: On",
                    modified: appState.isModified("XH_GPU_UPSCALER")
                ) {
                    Toggle(isOn: Binding(
                        get: { mfxOn },
                        set: { appState.setEnvValue($0 ? "metalfx" : "native", for: "XH_GPU_UPSCALER") }
                    )) {
                        Text(mfxOn ? "MetalFX" : (upscalerIsNative ? "Off: native" : "Bypass"))
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(mfxOn ? .white : .white.opacity(0.6))
                    }
                    .toggleStyle(.switch)
                    .controlSize(.small)
                }

                // 6. MetalFX Frame Generation
                let fgOn = appState.envValue(for: "XH_GPU_FRAMEGEN") == "metalfx"
                quickTile(
                    title: "Frame Gen",
                    icon: "hare.fill",
                    accent: VicePalette.cyan,
                    rec: "Rec: Off",
                    modified: appState.isModified("XH_GPU_FRAMEGEN")
                ) {
                    Toggle(isOn: Binding(
                        get: { fgOn },
                        set: { appState.setEnvValue($0 ? "metalfx" : "off", for: "XH_GPU_FRAMEGEN") }
                    )) {
                        Text(fgOn ? "MetalFX 2x" : "Off")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(fgOn ? VicePalette.cyan : .white.opacity(0.6))
                    }
                    .toggleStyle(.switch)
                    .controlSize(.small)
                }
            }
        }
    }

    private func quickTile<Content: View>(
        title: String,
        icon: String,
        accent: Color,
        rec: String,
        modified: Bool,
        @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 5) {
                Image(systemName: icon)
                    .font(.system(size: 11.5, weight: .bold))
                    .foregroundStyle(accent)
                Text(title)
                    .font(.system(size: 11.5, weight: .bold))
                    .foregroundStyle(.white.opacity(0.9))
                Spacer()
                if modified {
                    Circle()
                        .fill(VicePalette.amber)
                        .frame(width: 6, height: 6)
                }
            }

            content()

            Text(rec)
                .font(.system(size: 10, weight: .medium, design: .rounded))
                .foregroundStyle(.white.opacity(0.48))
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .glassCard(cornerRadius: 16, tintOpacity: 0.24, interactive: true)
    }

    // MARK: - Main Action Dock (Play + Collect Data + Launch Behavior)
    private var launchDockCard: some View {
        HStack(spacing: 16) {
            // Giant Play Button
            Button {
                appState.playTapped()
            } label: {
                HStack(spacing: 10) {
                    if appState.isLaunching {
                        ProgressView()
                            .controlSize(.small)
                    } else {
                        Image(systemName: "play.fill")
                            .font(.system(size: 16, weight: .black))
                    }
                    VStack(alignment: .leading, spacing: 1) {
                        Text(playButtonTitle)
                            .font(.system(size: 15, weight: .black, design: .rounded))
                            .tracking(0.6)
                        Text("\(renderScaleLabel)\(outputLabel) • \(texLabel) • \(appState.config.renderMode.shortLabel)\(appState.envValue(for: "XH_GPU_FRAMEGEN") == "metalfx" ? " • FG 2x" : "")")
                            .font(.system(size: 10.5, weight: .semibold))
                            .opacity(0.88)
                    }
                }
                .foregroundStyle(.white)
            }
            .buttonStyle(NeonPlayButtonStyle(disabled: !canPlay))
            .disabled(!canPlay)

            // Collect Data Button (Quick Dump Collector!)
            Button {
                appState.selectedTab = .collector
            } label: {
                HStack(spacing: 8) {
                    if appState.isCollecting {
                        ProgressView().controlSize(.small)
                    } else {
                        Image(systemName: "archivebox.fill")
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(VicePalette.cyan)
                    }
                    VStack(alignment: .leading, spacing: 1) {
                        Text("Collect Data")
                            .font(.system(size: 13, weight: .bold))
                            .foregroundStyle(.white)
                        Text("Send to developer")
                            .font(.system(size: 10, weight: .medium))
                            .foregroundStyle(.white.opacity(0.62))
                    }
                }
            }
            .buttonStyle(GlassActionButtonStyle(tint: VicePalette.cyan))
            .help("Bundle logs, env vars, screenshots & RUN_SUMMARY.md into a dated zip file to send to the developer.")

            Spacer()

            // Record Run Toggle + On-Launch Behavior
            VStack(alignment: .trailing, spacing: 8) {
                Toggle(isOn: $appState.config.recordNextRun) {
                    HStack(spacing: 5) {
                        Circle()
                            .fill(appState.config.recordNextRun ? VicePalette.crimson : .white.opacity(0.3))
                            .frame(width: 7, height: 7)
                        Text("Record Test Run (Shots + Stats)")
                            .font(.system(size: 11.5, weight: .semibold))
                            .foregroundStyle(.white.opacity(0.86))
                    }
                }
                .toggleStyle(.switch)
                .controlSize(.small)

                HStack(spacing: 8) {
                    Text("On Launch:")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(.white.opacity(0.65))
                        .fixedSize()
                    Picker("", selection: $appState.config.launchBehavior) {
                        ForEach(LaunchBehavior.allCases) { b in
                            Text(b.label).tag(b)
                        }
                    }
                    .labelsHidden()
                    .pickerStyle(.segmented)
                    .fixedSize()
                }
            }
        }
        .padding(18)
        .glassCard(cornerRadius: 20, tintOpacity: 0.30)
    }

    // MARK: - Footer Utilities
    private var footerUtilitiesStrip: some View {
        HStack(spacing: 12) {
            // Quick-Zip 1-click button
            Button {
                appState.quickCollectLatest()
            } label: {
                Label(
                    appState.isCollecting ? appState.collectorProgressText : "1-Click Zip Latest Run",
                    systemImage: "bolt.circle.fill"
                )
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(.white)
            }
            .buttonStyle(GlassActionButtonStyle(tint: VicePalette.emerald))
            .disabled(appState.isCollecting || appState.config.dumpFolderPath == nil)

            // Presets Menu
            Menu {
                ForEach(EnvCatalog.presets) { preset in
                    Button {
                        appState.applyPreset(preset)
                    } label: {
                        Label(preset.name, systemImage: preset.icon)
                    }
                }
            } label: {
                Label(appState.activePresetName ?? "M4 Air 16GB Preset", systemImage: "laptopcomputer")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.white)
            }
            .menuStyle(.borderlessButton)
            .padding(.horizontal, 14)
            .padding(.vertical, 9)
            .glassCard(cornerRadius: 99, tintOpacity: 0.22, interactive: true)
            .fixedSize()

            // CLI Preview Popover
            Button {
                showCLIPopover.toggle()
            } label: {
                Label("CLI Command", systemImage: "terminal.fill")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.white.opacity(0.9))
            }
            .buttonStyle(GlassActionButtonStyle())
            .popover(isPresented: $showCLIPopover, arrowEdge: .top) {
                VStack(alignment: .leading, spacing: 10) {
                    HStack {
                        Text("Equivalent Launch Command")
                            .font(.system(size: 13, weight: .bold))
                        Spacer()
                        Button {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(appState.cliPreview(), forType: .string)
                            appState.showBanner("Copied Command", detail: "Launch command copied to clipboard.", isError: false)
                        } label: {
                            Label("Copy", systemImage: "doc.on.doc")
                                .font(.system(size: 11.5, weight: .semibold))
                        }
                    }
                    ScrollView {
                        Text(appState.cliPreview())
                            .font(.system(size: 11, design: .monospaced))
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(width: 520, height: 240)
                }
                .padding(14)
            }

            // Shader warm-up state; a click prepares them
            Button {
                appState.showWarmupPrompt = true
            } label: {
                Label(shaderPillText, systemImage: shadersPrepared ? "flame.fill" : "flame")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.white.opacity(0.9))
            }
            .buttonStyle(GlassActionButtonStyle(tint: shadersPrepared ? VicePalette.emerald : VicePalette.amber))
            .disabled(appState.validationReport?.isPlayable != true || appState.isLaunching || appState.warmup != nil)
            .help("Runs the opening of the game unseen once, so its shaders are compiled before you play. Kept in MetalVI's data folder.")

            Spacer()

            if let last = appState.config.lastRun {
                Text("Last run: \(last.runName)")
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(.white.opacity(0.55))
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
    }

    /// The size rendered inside, when it is not the screen resolution itself.
    private var renderScaleLabel: String {
        if DisplayInfo.isNative(appState.envValue(for: "XH_GPU_UPSCALER")) { return "Native " }
        let scale = DisplayInfo.renderScale(appState.envValue(for: "XH_TITLE_RENDER_SCALE"))
        guard scale < 0.995 else { return "" }
        let inside = DisplayInfo.renderSize(output: DisplayInfo.outputSize(appState.envValue(for: "XH_TITLE_OUTPUT")), scale: scale)
        return "\(inside.width)x\(inside.height) → "
    }

    private var upscalerIsNative: Bool {
        DisplayInfo.isNative(appState.envValue(for: "XH_GPU_UPSCALER"))
    }

    /// The render scales offered, each with the size it gives at the chosen screen resolution;
    /// the stored value is among them whatever it is.
    private var renderScaleChoices: [(value: String, label: String)] {
        let output = DisplayInfo.outputSize(appState.envValue(for: "XH_TITLE_OUTPUT"))
        if upscalerIsNative {
            return [(appState.envValue(for: "XH_TITLE_RENDER_SCALE"), "\(output.width)x\(output.height) (100%)")]
        }
        var values = ["1.0", "0.85", "0.75", "", "0.5001", "0.4448", "0.4001", "0.3334"]
        let current = appState.envValue(for: "XH_TITLE_RENDER_SCALE")
        if !values.contains(current) { values.append(current) }
        return values
            .map { (value: $0, scale: DisplayInfo.renderScale($0)) }
            .sorted { $0.scale > $1.scale }
            .map { entry in
                let inside = DisplayInfo.renderSize(output: output, scale: entry.scale)
                return (entry.value, "\(inside.width)x\(inside.height) (\(Int((entry.scale * 100).rounded()))%)")
            }
    }

    private var outputLabel: String {
        let out = DisplayInfo.outputSize(appState.envValue(for: "XH_TITLE_OUTPUT"))
        let full = appState.envValue(for: "XH_WINDOW_MODE") == "fullscreen"
        return "\(out.width)x\(out.height)" + (full ? " Full Screen" : "")
    }

    private var texLabel: String {
        let v = appState.envValue(for: "XH_GPU_TEXTURE_MAX")
        return v.isEmpty ? "Full Tex" : "\(v)x Tex"
    }

    private func binding(for key: String) -> Binding<String> {
        Binding(
            get: { appState.envValue(for: key) },
            set: { appState.setEnvValue($0, for: key) }
        )
    }
}
