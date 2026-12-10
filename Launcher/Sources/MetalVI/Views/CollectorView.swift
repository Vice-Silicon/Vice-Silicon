import SwiftUI
import AppKit

struct CollectorView: View {
    @EnvironmentObject var appState: AppState
    @ViewState private var selectedSourceID: String = ""
    @ViewState private var includeLogs: Bool = true
    @ViewState private var includeEnvAndRepro: Bool = true
    @ViewState private var includeSystemInfo: Bool = true
    @ViewState private var includeAISummary: Bool = true
    @ViewState private var includeTelemetryAndCrashes: Bool = true
    @ViewState private var screenshotMode: ScreenshotCollectionMode = .aiOptimized
    @ViewState private var maxFrames: Int = 12
    @ViewState private var runNotes: String = ""

    private var selectedSource: DiscoveredRunSource? {
        appState.discoveredSources.first(where: { $0.id == selectedSourceID })
            ?? appState.discoveredSources.first
    }

    var body: some View {
        ScrollView {
            VStack(spacing: 18) {
                headerCard
                configurationCard
                collectedHistoryCard
            }
            .padding(22)
        }
        .onAppear {
            appState.refreshDiscoveredSources()
            if selectedSourceID.isEmpty, let first = appState.discoveredSources.first {
                selectedSourceID = first.id
            }
            if appState.generatedRunName.isEmpty {
                appState.regenerateRunName()
            }
        }
        .onChange(of: appState.discoveredSources) { _, newVal in
            if selectedSourceID.isEmpty || !newVal.contains(where: { $0.id == selectedSourceID }) {
                selectedSourceID = newVal.first?.id ?? ""
            }
        }
    }

    // MARK: - Header
    private var headerCard: some View {
        HStack(spacing: 16) {
            ZStack {
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(VicePalette.cyan.opacity(0.18))
                    .frame(width: 54, height: 54)
                Image(systemName: "archivebox.fill")
                    .font(.system(size: 24, weight: .bold))
                    .foregroundStyle(VicePalette.cyan)
            }

            VStack(alignment: .leading, spacing: 4) {
                Text("Developer Run Dump Collector")
                    .font(.system(size: 20, weight: .bold, design: .rounded))
                    .foregroundStyle(.white)
                Text("Package logs, active env vars, reproduction scripts, compressed contact sheets & a RUN_SUMMARY.md into one dated zip to send to the developer.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.white.opacity(0.70))
            }

            Spacer()

            if let folder = appState.config.dumpFolderPath {
                Button {
                    let dir = URL(fileURLWithPath: folder).appendingPathComponent("collected_runs", isDirectory: true)
                    try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                    NSWorkspace.shared.open(dir)
                } label: {
                    Label("Open Zips Folder", systemImage: "folder")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(.white)
                }
                .buttonStyle(GlassActionButtonStyle())
            }
        }
        .padding(18)
        .glassCard(cornerRadius: 20, tintOpacity: 0.28)
    }

    // MARK: - Configuration Card
    private var configurationCard: some View {
        VStack(alignment: .leading, spacing: 16) {
            // Run Name + Auto-Generate
            VStack(alignment: .leading, spacing: 6) {
                Text("Generated Run Name (Zip Filename)")
                    .font(.system(size: 12, weight: .bold))
                    .foregroundStyle(.white.opacity(0.82))

                HStack(spacing: 10) {
                    TextField("YYYY-MM-DD_HH-mm_run-name", text: $appState.generatedRunName)
                        .textFieldStyle(.roundedBorder)
                        .font(.system(size: 13, weight: .medium, design: .monospaced))

                    Text(".zip")
                        .font(.system(size: 12.5, weight: .bold, design: .monospaced))
                        .foregroundStyle(VicePalette.cyan)

                    Button {
                        appState.regenerateRunName()
                    } label: {
                        Label("New Name", systemImage: "dice.fill")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(.white)
                    }
                    .buttonStyle(GlassActionButtonStyle(tint: VicePalette.magenta))
                }
            }

            Divider().overlay(Color.white.opacity(0.10))

            // Source Run Picker
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Data Source to Collect From")
                        .font(.system(size: 12, weight: .bold))
                        .foregroundStyle(.white.opacity(0.82))
                    Spacer()
                    Button {
                        appState.refreshDiscoveredSources()
                    } label: {
                        Label("Refresh Runs", systemImage: "arrow.clockwise")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(VicePalette.cyan)
                    }
                    .buttonStyle(.plain)
                }

                if appState.discoveredSources.isEmpty {
                    Text("No logs found yet under analysis/host/. Launch a session or point to a dump folder first.")
                        .font(.system(size: 12))
                        .foregroundStyle(.white.opacity(0.55))
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: 10).fill(Color.white.opacity(0.05)))
                } else {
                    Picker("", selection: $selectedSourceID) {
                        ForEach(appState.discoveredSources) { src in
                            Text("\(src.label) — \(src.modifiedAt.formatted(date: .abbreviated, time: .shortened))")
                                .tag(src.id)
                        }
                    }
                    .labelsHidden()
                    .pickerStyle(.menu)

                    if let src = selectedSource {
                        HStack(spacing: 10) {
                            if src.logPath != nil { PillBadge(text: "Log Found", color: VicePalette.emerald, icon: "doc.text.fill") }
                            if src.envPath != nil { PillBadge(text: "Env Snapshot", color: VicePalette.cyan, icon: "list.bullet.rectangle") }
                            if src.screenshotDir != nil { PillBadge(text: "Screenshots Available", color: VicePalette.magenta, icon: "photo.stack.fill") }
                            if !src.sidecarPaths.isEmpty { PillBadge(text: "\(src.sidecarPaths.count) Telemetry Files", color: VicePalette.amber, icon: "waveform.path.ecg") }
                        }
                    }
                }
            }

            Divider().overlay(Color.white.opacity(0.10))

            // Inclusion Toggles Grid
            VStack(alignment: .leading, spacing: 10) {
                Text("What to Include in the Bundle")
                    .font(.system(size: 12, weight: .bold))
                    .foregroundStyle(.white.opacity(0.82))

                LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: 10) {
                    optionToggle("RUN_SUMMARY.md Report", subtitle: "Structured summary, settings diff & log highlights", isOn: $includeAISummary)
                    optionToggle("Run Logs & Error Extracts", subtitle: "run.log + log_tail_500.txt + log_highlights.txt", isOn: $includeLogs)
                    optionToggle("Env Vars & reproduce.sh", subtitle: "Exact environment + replayable shell script", isOn: $includeEnvAndRepro)
                    optionToggle("System, Metal & Git Info", subtitle: "Apple Silicon chip, RAM, macOS & wt/native HEAD", isOn: $includeSystemInfo)
                    optionToggle("Telemetry & Crash Reports", subtitle: "footprint, wired, others & recent xhost .ips", isOn: $includeTelemetryAndCrashes)
                }

                // Screenshot packaging picker
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Screenshot Packaging")
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(.white)
                        Text("Compact mode converts large 5MB BMPs into lightweight JPEGs + a single contact_sheet.jpg.")
                            .font(.system(size: 11))
                            .foregroundStyle(.white.opacity(0.58))
                    }
                    Spacer()
                    Picker("", selection: $screenshotMode) {
                        ForEach(ScreenshotCollectionMode.allCases) { mode in
                            Text(mode.rawValue).tag(mode)
                        }
                    }
                    .labelsHidden()
                    .frame(width: 280)

                    if screenshotMode == .aiOptimized {
                        Stepper("Max: \(maxFrames)", value: $maxFrames, in: 3...24, step: 3)
                            .font(.system(size: 11.5, weight: .semibold))
                            .foregroundStyle(.white)
                            .fixedSize()
                    }
                }
                .padding(10)
                .background(RoundedRectangle(cornerRadius: 12).fill(Color.white.opacity(0.05)))
            }

            // Optional Notes
            VStack(alignment: .leading, spacing: 6) {
                Text("Optional Run Notes (included in RUN_SUMMARY.md for the developer)")
                    .font(.system(size: 12, weight: .bold))
                    .foregroundStyle(.white.opacity(0.82))
                TextField("e.g. Tested 512x textures near Vice Beach; noticed flicker indoors with RT off…", text: $runNotes)
                    .textFieldStyle(.roundedBorder)
                    .font(.system(size: 12.5))
            }

            // Collect Action Row
            HStack {
                if appState.isCollecting {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(appState.collectorProgressText)
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(VicePalette.cyan)
                    }
                } else {
                    Text("Output: <DumpFolder>/collected_runs/\(appState.generatedRunName).zip")
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(.white.opacity(0.55))
                        .lineLimit(1)
                        .truncationMode(.middle)
                }

                Spacer()

                Button {
                    let opts = CollectionOptions(
                        runName: appState.generatedRunName,
                        source: selectedSource,
                        includeLogs: includeLogs,
                        includeEnvAndRepro: includeEnvAndRepro,
                        includeSystemInfo: includeSystemInfo,
                        includeAISummary: includeAISummary,
                        screenshotMode: screenshotMode,
                        maxSampledScreenshots: maxFrames,
                        includeTelemetryAndCrashes: includeTelemetryAndCrashes,
                        notes: runNotes
                    )
                    appState.collectData(options: opts)
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "arrow.down.doc.fill")
                            .font(.system(size: 14, weight: .bold))
                        Text(appState.isCollecting ? "Packaging…" : "Collect & Create Zip")
                            .font(.system(size: 14, weight: .bold, design: .rounded))
                    }
                    .foregroundStyle(.white)
                }
                .buttonStyle(NeonPlayButtonStyle(disabled: appState.isCollecting || appState.config.dumpFolderPath == nil))
                .disabled(appState.isCollecting || appState.config.dumpFolderPath == nil)
            }
        }
        .padding(18)
        .glassCard(cornerRadius: 20, tintOpacity: 0.26)
    }

    private func optionToggle(_ title: String, subtitle: String, isOn: Binding<Bool>) -> some View {
        Toggle(isOn: isOn) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(.white)
                Text(subtitle)
                    .font(.system(size: 10.5))
                    .foregroundStyle(.white.opacity(0.58))
                    .lineLimit(1)
            }
        }
        .toggleStyle(.checkbox)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 12).fill(Color.white.opacity(0.05)))
    }

    // MARK: - Collected Zip History
    private var collectedHistoryCard: some View {
        let validZips = appState.config.collectedZips.filter { FileManager.default.fileExists(atPath: $0.zipPath) }
        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Label("Collected Zip Bundles", systemImage: "clock.arrow.circlepath")
                    .font(.system(size: 14, weight: .bold, design: .rounded))
                    .foregroundStyle(.white)
                Spacer()
                if !validZips.isEmpty {
                    Button {
                        appState.config.collectedZips.removeAll()
                    } label: {
                        Text("Clear List")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(.white.opacity(0.6))
                    }
                    .buttonStyle(.plain)
                }
                Text("\(validZips.count) saved")
                    .font(.system(size: 11.5))
                    .foregroundStyle(.white.opacity(0.5))
            }

            if validZips.isEmpty {
                Text("No zip bundles created yet. Click \"Collect & Create Zip\" above to create a diagnostic bundle to send to the developer.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.white.opacity(0.55))
                    .padding(.vertical, 12)
            } else {
                VStack(spacing: 8) {
                    ForEach(validZips) { zip in
                        HStack(spacing: 12) {
                            Image(systemName: "doc.zipper")
                                .font(.system(size: 18))
                                .foregroundStyle(VicePalette.emerald)

                            VStack(alignment: .leading, spacing: 2) {
                                Text("\(zip.runName).zip")
                                    .font(.system(size: 12.5, weight: .semibold, design: .monospaced))
                                    .foregroundStyle(.white)
                                Text("\(ByteCountFormatter.string(fromByteCount: zip.sizeBytes, countStyle: .file)) • \(zip.includedFilesCount) files • \(zip.createdAt.formatted(date: .abbreviated, time: .shortened))")
                                    .font(.system(size: 11))
                                    .foregroundStyle(.white.opacity(0.58))
                            }

                            Spacer()

                            Button {
                                NSPasteboard.general.clearContents()
                                NSPasteboard.general.setString(zip.zipPath, forType: .string)
                                appState.showBanner("Copied Zip Path", detail: zip.zipPath, isError: false)
                            } label: {
                                Image(systemName: "doc.on.doc")
                                    .font(.system(size: 12))
                                    .foregroundStyle(.white.opacity(0.85))
                            }
                            .buttonStyle(GlassActionButtonStyle())
                            .help("Copy full path to clipboard")

                            Button {
                                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: zip.zipPath)])
                            } label: {
                                Label("Reveal", systemImage: "magnifyingglass")
                                    .font(.system(size: 11.5, weight: .semibold))
                                    .foregroundStyle(.white)
                            }
                            .buttonStyle(GlassActionButtonStyle(tint: VicePalette.cyan))

                            Button {
                                appState.config.collectedZips.removeAll { $0.id == zip.id }
                            } label: {
                                Image(systemName: "trash")
                                    .font(.system(size: 12))
                                    .foregroundStyle(VicePalette.crimson.opacity(0.85))
                            }
                            .buttonStyle(GlassActionButtonStyle())
                            .help("Remove from list")
                        }
                        .padding(10)
                        .background(RoundedRectangle(cornerRadius: 12).fill(Color.white.opacity(0.05)))
                    }
                }
            }
        }
        .padding(18)
        .glassCard(cornerRadius: 20, tintOpacity: 0.25)
    }
}
