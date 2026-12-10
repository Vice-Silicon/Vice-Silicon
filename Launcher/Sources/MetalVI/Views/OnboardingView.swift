import SwiftUI
import UniformTypeIdentifiers

struct OnboardingView: View {
    @EnvironmentObject var appState: AppState
    @ViewState private var isDropTargeted = false

    private var detectedDefaultFolder: String? {
        // The folder the .app bundle sits in. (No fixed path of the machine it was built on:
        // the bundle must not carry one.)
        let bundleParent = Bundle.main.bundleURL.deletingLastPathComponent().path
        let candidates = [
            bundleParent
        ]
        let fm = FileManager.default
        for c in candidates {
            if fm.fileExists(atPath: (c as NSString).appendingPathComponent("game_scarlett_master.exe")) {
                return c
            }
        }
        return nil
    }

    var body: some View {
        VStack(spacing: 22) {
            // Header
            VStack(spacing: 10) {
                if let url = Bundle.main.url(forResource: "MetalVILogo", withExtension: "png"),
                   let logo = NSImage(contentsOf: url) {
                    Image(nsImage: logo)
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                        .frame(width: 72, height: 72)
                        .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: 18, style: .continuous)
                                .strokeBorder(Color.white.opacity(0.38), lineWidth: 1.2)
                        )
                        .shadow(color: VicePalette.magenta.opacity(0.45), radius: 18, y: 4)
                } else {
                    ZStack {
                        Circle()
                            .fill(VicePalette.accentGradient.opacity(0.22))
                            .frame(width: 68, height: 68)
                            .blur(radius: 10)
                        Image(systemName: "externaldrive.badge.checkmark")
                            .font(.system(size: 34, weight: .semibold))
                            .foregroundStyle(VicePalette.accentGradient)
                    }
                }

                Text("Welcome to MetalVI")
                    .font(.system(size: 26, weight: .bold, design: .rounded))
                    .foregroundStyle(.white)

                Text("Point MetalVI to your Scarlett dump folder. We'll verify `game_scarlett_master.exe`, core `.rpf` archives, and `data/`. The Metal host (`xhost`) and shader converter are built right into this app — no Rust or Xcode needed.")
                    .font(.system(size: 13))
                    .foregroundStyle(.white.opacity(0.72))
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 560)
            }

            // Folder Drop & Picker Card
            VStack(spacing: 14) {
                HStack(spacing: 12) {
                    Image(systemName: "folder.fill")
                        .font(.system(size: 20))
                        .foregroundStyle(VicePalette.cyan)

                    VStack(alignment: .leading, spacing: 2) {
                        Text(appState.config.dumpFolderPath ?? "No dump folder selected yet")
                            .font(.system(size: 13, weight: .semibold, design: .monospaced))
                            .foregroundStyle(appState.config.dumpFolderPath == nil ? .white.opacity(0.5) : .white)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Text("Drag & drop your dump folder here, or click Browse.")
                            .font(.system(size: 11.5))
                            .foregroundStyle(.white.opacity(0.55))
                    }

                    Spacer()

                    if let detected = detectedDefaultFolder, appState.config.dumpFolderPath != detected {
                        Button {
                            appState.selectDumpFolder(detected)
                        } label: {
                            Label("Use Detected", systemImage: "wand.and.stars")
                                .font(.system(size: 12, weight: .semibold))
                        }
                        .buttonStyle(GlassActionButtonStyle(tint: VicePalette.cyan))
                    }

                    Button {
                        appState.pickDumpFolderWithPanel()
                    } label: {
                        Label("Browse Folder…", systemImage: "folder.badge.plus")
                            .font(.system(size: 12.5, weight: .semibold))
                    }
                    .buttonStyle(GlassActionButtonStyle(tint: VicePalette.magenta))
                }
                .padding(16)
            }
            .glassCard(cornerRadius: 18, tintOpacity: isDropTargeted ? 0.42 : 0.25)
            .overlay(
                RoundedRectangle(cornerRadius: 18, style: .continuous)
                    .strokeBorder(
                        isDropTargeted ? VicePalette.cyan : Color.clear,
                        style: StrokeStyle(lineWidth: 2, dash: [6, 4])
                    )
            )
            .onDrop(of: [.fileURL], isTargeted: $isDropTargeted) { providers in
                guard let provider = providers.first else { return false }
                _ = provider.loadObject(ofClass: URL.self) { url, _ in
                    guard let url else { return }
                    DispatchQueue.main.async {
                        appState.selectDumpFolder(url.path)
                    }
                }
                return true
            }

            // Verification Report Card
            if appState.isValidating {
                HStack(spacing: 12) {
                    ProgressView()
                        .controlSize(.small)
                    Text("Inspecting Scarlett ROM files and data archives…")
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(.white.opacity(0.85))
                }
                .padding(24)
                .frame(maxWidth: .infinity)
                .glassCard(cornerRadius: 18)
            } else if let report = appState.validationReport {
                VStack(alignment: .leading, spacing: 12) {
                    HStack {
                        HStack(spacing: 8) {
                            Image(systemName: report.isPlayable ? "checkmark.seal.fill" : "exclamationmark.triangle.fill")
                                .foregroundStyle(report.isPlayable ? VicePalette.emerald : VicePalette.crimson)
                                .font(.system(size: 18))
                            VStack(alignment: .leading, spacing: 1) {
                                Text(report.isPlayable ? "Dump ROM Verified — Ready to Launch" : "Missing Required Game Files")
                                    .font(.system(size: 14, weight: .bold))
                                    .foregroundStyle(.white)
                                Text("\(report.gameTitle) • \(report.gameVersion) • \(report.formattedTotalSize) verified")
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(.white.opacity(0.65))
                            }
                        }
                        Spacer()
                        Button {
                            appState.validateFolder(report.folderPath, autoShowOnboardingIfInvalid: false)
                        } label: {
                            Label("Re-Check", systemImage: "arrow.clockwise")
                                .font(.system(size: 11.5, weight: .semibold))
                        }
                        .buttonStyle(GlassActionButtonStyle())
                    }

                    Divider().overlay(Color.white.opacity(0.12))

                    ScrollView {
                        VStack(spacing: 8) {
                            ForEach(report.items) { item in
                                HStack(spacing: 10) {
                                    Image(systemName: icon(for: item.severity))
                                        .font(.system(size: 14, weight: .semibold))
                                        .foregroundStyle(color(for: item.severity))
                                        .frame(width: 20)

                                    VStack(alignment: .leading, spacing: 1) {
                                        HStack(spacing: 6) {
                                            Text(item.label)
                                                .font(.system(size: 12.5, weight: .semibold))
                                                .foregroundStyle(.white)
                                            if item.required {
                                                PillBadge(text: "Required", color: .white.opacity(0.75))
                                            }
                                        }
                                        Text(item.detail)
                                            .font(.system(size: 11.5))
                                            .foregroundStyle(.white.opacity(0.65))
                                            .lineLimit(1)
                                    }

                                    Spacer()
                                }
                                .padding(.horizontal, 10)
                                .padding(.vertical, 6)
                                .background(
                                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                                        .fill(Color.white.opacity(0.04))
                                )
                            }
                        }
                    }
                    .frame(maxHeight: 230)
                }
                .padding(16)
                .glassCard(cornerRadius: 18)
            }

            // Action Footer
            HStack {
                if appState.validationReport != nil {
                    Button {
                        appState.showOnboarding = false
                    } label: {
                        Text(appState.validationReport?.isPlayable == true ? "Close" : "Continue Anyway (Limited)")
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(.white.opacity(0.75))
                    }
                    .buttonStyle(.plain)
                }

                Spacer()

                Button {
                    appState.showOnboarding = false
                } label: {
                    HStack(spacing: 8) {
                        Text("Enter MetalVI")
                            .font(.system(size: 14, weight: .bold, design: .rounded))
                        Image(systemName: "arrow.right")
                            .font(.system(size: 13, weight: .bold))
                    }
                    .foregroundStyle(.white)
                }
                .buttonStyle(NeonPlayButtonStyle(disabled: appState.validationReport?.isPlayable != true))
                .disabled(appState.validationReport?.isPlayable != true)
            }
        }
        .padding(28)
        .frame(width: 700)
        .background(AmbientBackdropView(splashImage: appState.splashImage))
    }

    private func icon(for severity: CheckSeverity) -> String {
        switch severity {
        case .ok: return "checkmark.circle.fill"
        case .warning: return "exclamationmark.triangle.fill"
        case .missing: return "xmark.octagon.fill"
        }
    }

    private func color(for severity: CheckSeverity) -> Color {
        switch severity {
        case .ok: return VicePalette.emerald
        case .warning: return VicePalette.amber
        case .missing: return VicePalette.crimson
        }
    }
}
