import SwiftUI
import AppKit

private enum SettingsFilter: Hashable {
    case all
    case modifiedOnly
    case category(EnvCategory)
    case romAndPaths
}

struct SettingsView: View {
    @EnvironmentObject var appState: AppState
    @ViewState private var searchText: String = ""
    @ViewState private var selectedFilter: SettingsFilter = .all
    @ViewState private var showLockSheet: Bool = false
    @ViewState private var pinInput: String = ""
    @ViewState private var newPinInput: String = ""
    @ViewState private var pinError: String? = nil

    @ViewState private var newCustomKey: String = ""
    @ViewState private var newCustomValue: String = ""

    private var filteredDefs: [EnvVarDefinition] {
        EnvCatalog.all.filter { def in
            switch selectedFilter {
            case .all: break
            case .modifiedOnly:
                guard appState.isModified(def.key) else { return false }
            case .category(let cat):
                guard def.category == cat else { return false }
            case .romAndPaths:
                return false
            }
            let q = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            if q.isEmpty { return true }
            return def.key.lowercased().contains(q)
                || def.title.lowercased().contains(q)
                || def.oneLiner.lowercased().contains(q)
        }
    }

    var body: some View {
        VStack(spacing: 14) {
            headerToolbar
            categoryPills
            ScrollView {
                VStack(spacing: 14) {
                    if selectedFilter == .romAndPaths {
                        romAndPathsSection
                        customEnvVarsSection
                    } else {
                        if appState.config.brotherLockEnabled {
                            brotherLockBanner
                        }
                        if filteredDefs.isEmpty {
                            VStack(spacing: 8) {
                                Image(systemName: "magnifyingglass")
                                    .font(.system(size: 28))
                                    .foregroundStyle(.white.opacity(0.4))
                                Text(selectedFilter == .modifiedOnly ? "All settings match your recommended defaults!" : "No environment variables match \"\(searchText)\"")
                                    .font(.system(size: 13.5, weight: .semibold))
                                    .foregroundStyle(.white.opacity(0.75))
                            }
                            .frame(maxWidth: .infinity)
                            .padding(40)
                            .glassCard(cornerRadius: 18)
                        } else {
                            ForEach(groupedCategories, id: \.self) { category in
                                categorySection(category)
                            }
                        }

                        if selectedFilter == .all && searchText.isEmpty {
                            romAndPathsSection
                            customEnvVarsSection
                        }
                    }
                }
                .padding(.horizontal, 22)
                .padding(.bottom, 24)
            }
        }
        .padding(.top, 18)
        .sheet(isPresented: $showLockSheet) {
            brotherLockSheet
        }
    }

    private var groupedCategories: [EnvCategory] {
        let present = Set(filteredDefs.map { $0.category })
        return EnvCategory.allCases.filter { present.contains($0) }
    }

    // MARK: - Top Toolbar
    private var headerToolbar: some View {
        HStack(spacing: 10) {
            // Search Box
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .foregroundStyle(.white.opacity(0.55))
                TextField(
                    "",
                    text: $searchText,
                    prompt: Text("Search XH_* variables or descriptions…").foregroundColor(.white.opacity(0.48))
                )
                .textFieldStyle(.plain)
                .font(.system(size: 13))
                .foregroundStyle(.white)
                if !searchText.isEmpty {
                    Button { searchText = "" } label: {
                        Image(systemName: "xmark.circle.fill")
                            .foregroundStyle(.white.opacity(0.45))
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .glassCard(cornerRadius: 12, tintOpacity: 0.25)

            // Presets
            Menu {
                ForEach(EnvCatalog.presets) { preset in
                    Button {
                        appState.applyPreset(preset)
                    } label: {
                        Text("\(preset.name) — \(preset.subtitle)")
                    }
                }
            } label: {
                Label("Presets", systemImage: "wand.and.stars")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.white)
            }
            .menuStyle(.borderlessButton)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .glassCard(cornerRadius: 12, tintOpacity: 0.25, interactive: true)
            .fixedSize()

            // Brother Lock Button
            Button {
                pinInput = ""
                newPinInput = appState.config.brotherLockPin
                pinError = nil
                showLockSheet = true
            } label: {
                Label(
                    appState.config.brotherLockEnabled ? "Advanced Locked" : "Advanced Unlocked",
                    systemImage: appState.config.brotherLockEnabled ? "lock.fill" : "lock.open.fill"
                )
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(appState.config.brotherLockEnabled ? VicePalette.amber : VicePalette.emerald)
            }
            .buttonStyle(GlassActionButtonStyle(tint: appState.config.brotherLockEnabled ? VicePalette.amber : VicePalette.emerald))

            // Reset All
            Button {
                appState.resetAllToRecommended()
            } label: {
                Label(
                    appState.modifiedEnvCount > 0 ? "Reset (\(appState.modifiedEnvCount))" : "Recommended",
                    systemImage: "arrow.counterclockwise"
                )
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(.white)
            }
            .buttonStyle(GlassActionButtonStyle(tint: appState.modifiedEnvCount > 0 ? VicePalette.magenta : .white))
            .disabled(appState.modifiedEnvCount == 0 && appState.config.renderMode == .lit)
        }
        .padding(.horizontal, 22)
    }

    // MARK: - Category Filter Pills (wraps cleanly — zero horizontal cutoff)
    private var categoryPills: some View {
        FlowLayout(spacing: 7) {
            filterPill("All (\(EnvCatalog.all.count))", icon: "square.grid.2x2", target: .all)
            filterPill("Modified (\(appState.modifiedEnvCount))", icon: "sparkle", target: .modifiedOnly)
            ForEach(EnvCategory.allCases) { cat in
                filterPill(cat.rawValue, icon: cat.icon, target: .category(cat))
            }
            filterPill("ROM & Paths", icon: "folder.fill", target: .romAndPaths)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 22)
    }

    private func filterPill(_ title: String, icon: String, target: SettingsFilter) -> some View {
        let isSelected = selectedFilter == target
        return Button {
            withAnimation(.easeInOut(duration: 0.16)) {
                selectedFilter = target
            }
        } label: {
            HStack(spacing: 5) {
                Image(systemName: icon)
                    .font(.system(size: 11, weight: .semibold))
                Text(title)
                    .font(.system(size: 11.5, weight: .semibold))
            }
            .foregroundStyle(isSelected ? .white : .white.opacity(0.72))
            .padding(.horizontal, 12)
            .padding(.vertical, 6.5)
            .background(
                Capsule()
                    .fill(isSelected ? VicePalette.magenta.opacity(0.32) : Color.white.opacity(0.08))
                    .overlay(
                        Capsule().strokeBorder(
                            isSelected ? VicePalette.magenta.opacity(0.85) : Color.white.opacity(0.14),
                            lineWidth: 1
                        )
                    )
            )
        }
        .buttonStyle(.plain)
    }

    // MARK: - Brother Lock Banner
    private var brotherLockBanner: some View {
        HStack(spacing: 10) {
            Image(systemName: "shield.lefthalf.filled")
                .foregroundStyle(VicePalette.amber)
                .font(.system(size: 15))
            Text("Brother-Proof Lock is ON — safe Display, Texture, RT, MetalFX & Audio controls are open, while deep engine flags are read-only.")
                .font(.system(size: 12))
                .foregroundStyle(.white.opacity(0.82))
            Spacer()
            Button("Unlock") {
                pinInput = ""
                pinError = nil
                showLockSheet = true
            }
            .font(.system(size: 11.5, weight: .bold))
            .foregroundStyle(VicePalette.amber)
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .glassCard(cornerRadius: 14, tintOpacity: 0.22)
    }

    // MARK: - Category Section
    private func categorySection(_ category: EnvCategory) -> some View {
        let items = filteredDefs.filter { $0.category == category }
        return VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Image(systemName: category.icon)
                    .foregroundStyle(VicePalette.cyan)
                    .font(.system(size: 13, weight: .bold))
                Text(category.rawValue)
                    .font(.system(size: 14, weight: .bold, design: .rounded))
                    .foregroundStyle(.white)
                Spacer()
                Text("\(items.count) vars")
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(.white.opacity(0.45))
            }
            .padding(.horizontal, 4)

            VStack(spacing: 1) {
                ForEach(Array(items.enumerated()), id: \.element.id) { idx, def in
                    envRow(def)
                    if idx < items.count - 1 {
                        Divider().overlay(Color.white.opacity(0.08))
                    }
                }
            }
            .padding(10)
            .glassCard(cornerRadius: 18, tintOpacity: 0.25)
        }
    }

    private func envRow(_ def: EnvVarDefinition) -> some View {
        let locked = def.isAdvanced && appState.config.brotherLockEnabled
        let modified = appState.isModified(def.key)

        return HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(def.title)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(locked ? .white.opacity(0.65) : .white)

                    Text(def.key)
                        .font(.system(size: 10, weight: .medium, design: .monospaced))
                        .foregroundStyle(VicePalette.cyan.opacity(0.9))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Capsule().fill(VicePalette.cyan.opacity(0.12)))

                    PillBadge(text: "Rec: \(def.recommendedLabel)", color: VicePalette.emerald.opacity(0.95))

                    if modified {
                        PillBadge(text: "Modified", color: VicePalette.amber)
                    }
                    if locked {
                        Image(systemName: "lock.fill")
                            .font(.system(size: 10))
                            .foregroundStyle(VicePalette.amber.opacity(0.8))
                    }
                }

                // Strictly 1 short line description
                Text(def.oneLiner)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.white.opacity(0.60))
                    .lineLimit(1)
                    .truncationMode(.tail)
            }

            Spacer(minLength: 8)

            HStack(spacing: 8) {
                envControl(for: def)
                    .disabled(locked)
                    .opacity(locked ? 0.55 : 1.0)

                Group {
                    if modified && !locked {
                        Button {
                            appState.resetEnv(def.key)
                        } label: {
                            Image(systemName: "arrow.counterclockwise")
                                .font(.system(size: 11, weight: .bold))
                                .foregroundStyle(VicePalette.amber)
                                .frame(width: 24, height: 24)
                                .background(Circle().fill(VicePalette.amber.opacity(0.14)))
                        }
                        .buttonStyle(.plain)
                        .help("Reset \(def.key) to recommended (\(def.recommendedLabel))")
                    } else {
                        Color.clear.frame(width: 24, height: 24)
                    }
                }
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 9)
    }

    @ViewBuilder
    private func envControl(for def: EnvVarDefinition) -> some View {
        let current = appState.envValue(for: def.key)

        switch def.control {
        case .toggle(let onVal, let offVal):
            Toggle("", isOn: Binding(
                get: { current == onVal },
                set: { appState.setEnvValue($0 ? onVal : offVal, for: def.key) }
            ))
            .labelsHidden()
            .toggleStyle(.switch)
            .controlSize(.small)

        case .picker(let options):
            let pickerOptions = def.key == "XH_TITLE_OUTPUT"
                ? DisplayInfo.outputOptions(including: current)
                : options
            Picker("", selection: Binding(
                get: { current },
                set: { appState.setEnvValue($0, for: def.key) }
            )) {
                ForEach(pickerOptions) { opt in
                    Text(opt.label).tag(opt.value)
                }
            }
            .labelsHidden()
            .pickerStyle(.menu)
            .frame(width: 190, alignment: .trailing)

        case .slider(let minVal, let maxVal, let step, let unit, let isInt):
            let numeric = Double(current) ?? Double(def.recommendedValue) ?? minVal
            HStack(spacing: 8) {
                Slider(
                    value: Binding(
                        get: { min(max(numeric, minVal), maxVal) },
                        set: { newVal in
                            if isInt {
                                appState.setEnvValue(String(Int(round(newVal))), for: def.key)
                            } else {
                                appState.setEnvValue(String(format: "%.1f", newVal), for: def.key)
                            }
                        }
                    ),
                    in: minVal...maxVal,
                    step: step
                )
                .frame(width: 120)

                Text(isInt ? "\(Int(round(numeric)))\(unit.isEmpty ? "" : " \(unit)")" : String(format: "%.1f%@", numeric, unit))
                    .font(.system(size: 11.5, weight: .semibold, design: .monospaced))
                    .foregroundStyle(.white.opacity(0.9))
                    .frame(width: 68, alignment: .trailing)
            }

        case .renderScale:
            // With the upscaler off the game renders at the screen resolution: nothing to choose.
            let native = DisplayInfo.isNative(appState.envValue(for: "XH_GPU_UPSCALER"))
            let scale = native ? 1.0 : DisplayInfo.renderScale(current)
            let inside = DisplayInfo.renderSize(output: DisplayInfo.outputSize(appState.envValue(for: "XH_TITLE_OUTPUT")), scale: scale)
            HStack(spacing: 8) {
                Slider(
                    value: Binding(
                        get: { scale },
                        set: { appState.setEnvValue(String(format: "%.2f", $0), for: def.key) }
                    ),
                    in: 0.34...1.0,
                    step: 0.01
                )
                .frame(width: 120)
                .disabled(native)
                .opacity(native ? 0.45 : 1.0)

                Text("\(Int((scale * 100).rounded()))% · \(inside.width)x\(inside.height)")
                    .font(.system(size: 11.5, weight: .semibold, design: .monospaced))
                    .foregroundStyle(.white.opacity(0.9))
                    .frame(width: 112, alignment: .trailing)
                    .help(native ? "The upscaler is off: the game renders at the screen resolution." : "Rendered inside at \(inside.width)x\(inside.height), then brought up to the screen resolution by the upscaler.")
            }

        case .text(let placeholder):
            TextField(placeholder, text: Binding(
                get: { current },
                set: { appState.setEnvValue($0, for: def.key) }
            ))
            .textFieldStyle(.roundedBorder)
            .font(.system(size: 11.5, design: .monospaced))
            .frame(width: 220)
        }
    }

    private var shaderStateIsPrepared: Bool { appState.shaderState.isPrepared }

    private var shaderStateText: String {
        switch appState.shaderState {
        case .prepared(let date):
            return "Prepared on \(date.formatted(date: .abbreviated, time: .shortened)) for the runtime in use."
        case .partly(let date):
            return "Partly prepared on \(date.formatted(date: .abbreviated, time: .shortened)): the pass was stopped before its end. Prepare Again does the rest."
        case .otherRuntime:
            return "Prepared for another version of the runtime; this version may make them anew."
        case .notPrepared:
            return "Not prepared yet: the game compiles them while you play."
        }
    }

    // MARK: - ROM, xhost Binary & Save State Section
    private var romAndPathsSection: some View {
        let locked = appState.config.brotherLockEnabled
        let bundled = BundledRuntime.inspect()
        return VStack(alignment: .leading, spacing: 10) {
            Label("ROM Location, xhost Build & Save State", systemImage: "externaldrive.fill")
                .font(.system(size: 14, weight: .bold, design: .rounded))
                .foregroundStyle(.white)
                .padding(.horizontal, 4)

            VStack(spacing: 12) {
                // Standalone Runtime Status Banner
                HStack(spacing: 10) {
                    Image(systemName: bundled.isFullyBundled ? "shippingbox.fill" : "exclamationmark.triangle.fill")
                        .font(.system(size: 16))
                        .foregroundStyle(bundled.isFullyBundled ? VicePalette.emerald : VicePalette.amber)
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text(bundled.isFullyBundled ? "Standalone App Runtime Embedded" : "External Runtime Mode")
                                .font(.system(size: 12.5, weight: .bold))
                                .foregroundStyle(.white)
                            if bundled.isFullyBundled {
                                PillBadge(text: "Zero Tooling Needed", color: VicePalette.emerald)
                            }
                        }
                        Text(bundled.isFullyBundled
                             ? "Includes xhost, libmetalirconverter.dylib, \(bundled.nativeMetallibCount) Metal kernels & seed save\(bundled.buildStamp.map { " • \($0)" } ?? ""). Copy this .app + ROM folder to any Apple Silicon Mac."
                             : "Rebuild with Launcher/build_app.sh to embed xhost & libmetalirconverter.dylib inside the .app.")
                            .font(.system(size: 11))
                            .foregroundStyle(.white.opacity(0.65))
                    }
                    Spacer()
                }
                .padding(10)
                .background(RoundedRectangle(cornerRadius: 12).fill(Color.white.opacity(0.05)))

                Divider().overlay(Color.white.opacity(0.08))

                // Dump ROM path
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Scarlett Dump ROM Folder")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(.white)
                        Text(appState.config.dumpFolderPath ?? "Not configured")
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(.white.opacity(0.65))
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    Spacer()
                    Button("Verify ROM…") { appState.showOnboarding = true }
                        .buttonStyle(GlassActionButtonStyle(tint: VicePalette.emerald))
                    Button("Change…") { appState.pickDumpFolderWithPanel() }
                        .buttonStyle(GlassActionButtonStyle(tint: VicePalette.cyan))
                        .disabled(locked)
                }

                Divider().overlay(Color.white.opacity(0.08))

                // xhost Binary Picker
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text("Native Metal xhost Build")
                                .font(.system(size: 13, weight: .semibold))
                                .foregroundStyle(.white)
                            PillBadge(text: "Rec: Bundled native/metal", color: VicePalette.emerald)
                        }
                        Text("Uses the packaged native/metal xhost build (or live wt/native on dev Mac).")
                            .font(.system(size: 11.5))
                            .foregroundStyle(.white.opacity(0.6))
                    }
                    Spacer()
                    if let bins = appState.validationReport?.detectedBinaries, !bins.isEmpty {
                        Picker("", selection: Binding(
                            get: { appState.config.xhostBinaryPath ?? bins.first?.path ?? "" },
                            set: {
                                appState.config.xhostBinaryPath = $0
                                if let f = appState.config.dumpFolderPath {
                                    appState.validateFolder(f, autoShowOnboardingIfInvalid: false)
                                }
                            }
                        )) {
                            ForEach(bins) { b in
                                Text(b.displayName).tag(b.path)
                            }
                        }
                        .labelsHidden()
                        .frame(width: 210)
                        .disabled(locked)
                    }
                    Button("Browse…") { appState.pickCustomBinaryWithPanel() }
                        .buttonStyle(GlassActionButtonStyle())
                        .disabled(locked)
                }

                Divider().overlay(Color.white.opacity(0.08))

                // Save State Picker
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text("Save State Profile (XH_STATE_DIR)")
                                .font(.system(size: 13, weight: .semibold))
                                .foregroundStyle(.white)
                            PillBadge(text: "Rec: user_state", color: VicePalette.emerald)
                        }
                        Text("Pick your main user_state or boot from a state_backup copy. Saves are kept in MetalVI's data folder (below).")
                            .font(.system(size: 11.5))
                            .foregroundStyle(.white.opacity(0.6))
                    }
                    Spacer()
                    Picker("", selection: $appState.config.saveStateName) {
                        ForEach(appState.validationReport?.saveStates ?? ["user_state"], id: \.self) { st in
                            Text(st.hasPrefix("backup:") ? "Backup: \(st.dropFirst(7))" : "Main (user_state)").tag(st)
                        }
                    }
                    .labelsHidden()
                    .frame(width: 210)
                    .disabled(locked)
                }

                Divider().overlay(Color.white.opacity(0.08))

                // MetalVI's data folder
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text("MetalVI Data Folder")
                                .font(.system(size: 13, weight: .semibold))
                                .foregroundStyle(.white)
                            PillBadge(
                                text: appState.dataFolderIsDefault ? "Default" : "Chosen",
                                color: appState.dataFolderIsDefault ? VicePalette.emerald : VicePalette.cyan
                            )
                        }
                        Text(appState.dataFolderDisplay)
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(.white.opacity(0.65))
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Text("Settings, saves and prepared shaders (Saves, ShaderCache). Changing it copies settings and saves and moves the shaders.")
                            .font(.system(size: 11))
                            .foregroundStyle(.white.opacity(0.5))
                    }
                    Spacer()
                    Button("Show") { NSWorkspace.shared.open(MetalVIData.rootURL) }
                        .buttonStyle(GlassActionButtonStyle())
                    if !appState.dataFolderIsDefault {
                        Button("Use Default") { appState.resetDataFolderToDefault() }
                            .buttonStyle(GlassActionButtonStyle())
                            .disabled(locked)
                    }
                    Button("Change…") { appState.pickDataFolderWithPanel() }
                        .buttonStyle(GlassActionButtonStyle(tint: VicePalette.cyan))
                        .disabled(locked)
                }

                Divider().overlay(Color.white.opacity(0.08))

                // Prepared shaders
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Prepared Shaders")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(.white)
                        Text(shaderStateText)
                            .font(.system(size: 11.5))
                            .foregroundStyle(.white.opacity(0.6))
                        Text("MetalVI runs the opening of the game unseen and unheard for about \(ShaderWarmupService.defaultSeconds / 60) minutes, so its shaders are compiled before you play. Kept in ShaderCache in the data folder.")
                            .font(.system(size: 11))
                            .foregroundStyle(.white.opacity(0.5))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer()
                    Button(shaderStateIsPrepared ? "Prepare Again" : "Prepare Now") { appState.startWarmup() }
                        .buttonStyle(GlassActionButtonStyle(tint: VicePalette.amber))
                        .disabled(appState.validationReport?.isPlayable != true || appState.warmup != nil || appState.isLaunching)
                }

                Divider().overlay(Color.white.opacity(0.08))

                // Launch Behavior
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Launcher Behavior When Game Opens")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(.white)
                        Text(appState.config.launchBehavior.description)
                            .font(.system(size: 11.5))
                            .foregroundStyle(.white.opacity(0.6))
                    }
                    Spacer()
                    Picker("", selection: $appState.config.launchBehavior) {
                        ForEach(LaunchBehavior.allCases) { b in
                            Text(b.label).tag(b)
                        }
                    }
                    .labelsHidden()
                    .pickerStyle(.segmented)
                    .frame(width: 290)
                }
            }
            .padding(16)
            .glassCard(cornerRadius: 18, tintOpacity: 0.25)
        }
    }

    // MARK: - Custom Extra Env Vars
    private var customEnvVarsSection: some View {
        let locked = appState.config.brotherLockEnabled
        return VStack(alignment: .leading, spacing: 10) {
            Label("Custom Extra Environment Variables", systemImage: "terminal.fill")
                .font(.system(size: 14, weight: .bold, design: .rounded))
                .foregroundStyle(.white)
                .padding(.horizontal, 4)

            VStack(spacing: 10) {
                Text("Add any new or experimental XH_* / VICTORY_* flags without updating the launcher.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(.white.opacity(0.62))
                    .frame(maxWidth: .infinity, alignment: .leading)

                ForEach($appState.config.customEnvVars) { $item in
                    HStack(spacing: 8) {
                        Toggle("", isOn: $item.enabled)
                            .labelsHidden()
                            .toggleStyle(.switch)
                            .controlSize(.small)
                        TextField("XH_VAR_NAME", text: $item.key)
                            .textFieldStyle(.roundedBorder)
                            .font(.system(size: 12, design: .monospaced))
                        Text("=")
                            .foregroundStyle(.white.opacity(0.5))
                        TextField("value", text: $item.value)
                            .textFieldStyle(.roundedBorder)
                            .font(.system(size: 12, design: .monospaced))
                        Button {
                            appState.config.customEnvVars.removeAll { $0.id == item.id }
                        } label: {
                            Image(systemName: "trash")
                                .foregroundStyle(VicePalette.crimson)
                        }
                        .buttonStyle(.plain)
                    }
                    .disabled(locked)
                }

                HStack(spacing: 8) {
                    TextField("New key (e.g. XH_GPU_BVH_LOG)", text: $newCustomKey)
                        .textFieldStyle(.roundedBorder)
                        .font(.system(size: 12, design: .monospaced))
                    TextField("Value (e.g. 1)", text: $newCustomValue)
                        .textFieldStyle(.roundedBorder)
                        .font(.system(size: 12, design: .monospaced))
                        .frame(width: 150)
                    Button {
                        let k = newCustomKey.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !k.isEmpty else { return }
                        appState.config.customEnvVars.append(CustomEnvVar(key: k, value: newCustomValue))
                        newCustomKey = ""
                        newCustomValue = ""
                    } label: {
                        Label("Add", systemImage: "plus")
                            .font(.system(size: 12, weight: .semibold))
                    }
                    .buttonStyle(GlassActionButtonStyle(tint: VicePalette.cyan))
                }
                .disabled(locked)
            }
            .padding(16)
            .glassCard(cornerRadius: 18, tintOpacity: 0.25)
        }
    }

    // MARK: - Brother Lock Modal
    private var brotherLockSheet: some View {
        VStack(spacing: 16) {
            Image(systemName: appState.config.brotherLockEnabled ? "lock.shield.fill" : "lock.open.fill")
                .font(.system(size: 32))
                .foregroundStyle(VicePalette.amber)

            Text(appState.config.brotherLockEnabled ? "Unlock Advanced Engine Settings" : "Lock Advanced Settings (Brother-Proof)")
                .font(.system(size: 17, weight: .bold, design: .rounded))
                .foregroundStyle(.white)

            Text(appState.config.brotherLockEnabled
                 ? (appState.config.brotherLockPin.isEmpty
                    ? "Unlock to edit shaders, memory, and diagnostic environment variables."
                    : "Enter your PIN to unlock advanced engine variables.")
                 : "Protects deep XH_* engine variables from accidental changes. Optional: set a 4-digit PIN.")
                .font(.system(size: 12.5))
                .foregroundStyle(.white.opacity(0.72))
                .multilineTextAlignment(.center)

            if appState.config.brotherLockEnabled {
                if !appState.config.brotherLockPin.isEmpty {
                    SecureField("Enter PIN", text: $pinInput)
                        .textFieldStyle(.roundedBorder)
                        .frame(width: 180)
                }
                if let pinError {
                    Text(pinError)
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(VicePalette.crimson)
                }
                HStack(spacing: 12) {
                    Button("Cancel") { showLockSheet = false }
                        .buttonStyle(GlassActionButtonStyle())
                    Button("Unlock Advanced") {
                        if appState.config.brotherLockPin.isEmpty || pinInput == appState.config.brotherLockPin {
                            appState.config.brotherLockEnabled = false
                            showLockSheet = false
                        } else {
                            pinError = "Incorrect PIN. Try again."
                        }
                    }
                    .buttonStyle(GlassActionButtonStyle(tint: VicePalette.emerald))
                }
            } else {
                SecureField("Optional PIN (leave blank for simple toggle)", text: $newPinInput)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 260)
                HStack(spacing: 12) {
                    Button("Cancel") { showLockSheet = false }
                        .buttonStyle(GlassActionButtonStyle())
                    Button("Enable Lock") {
                        appState.config.brotherLockPin = newPinInput.trimmingCharacters(in: .whitespacesAndNewlines)
                        appState.config.brotherLockEnabled = true
                        showLockSheet = false
                    }
                    .buttonStyle(GlassActionButtonStyle(tint: VicePalette.amber))
                }
            }
        }
        .padding(24)
        .frame(width: 400)
        .background(AmbientBackdropView(splashImage: appState.splashImage))
    }
}
