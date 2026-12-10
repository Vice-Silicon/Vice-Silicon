import SwiftUI
import AppKit

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)

        DispatchQueue.main.async {
            for window in NSApp.windows {
                window.titlebarAppearsTransparent = true
                window.titleVisibility = .hidden
                window.isOpaque = false
                window.backgroundColor = .clear
                window.isMovableByWindowBackground = true
                window.styleMask.insert(.fullSizeContentView)
                window.appearance = NSAppearance(named: .darkAqua)
            }
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        // (A warm-up pass is MetalVI's own child: it does not outlive MetalVI.)
        ShaderWarmupService.endRunningPass()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}

@main
struct MetalVIApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var appDelegate
    @StateObject private var appState = AppState()

    var body: some Scene {
        WindowGroup("Vice Silicon") {
            ContentView()
                .environmentObject(appState)
                .preferredColorScheme(.dark)
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 760, height: 820)
        .commands {
            CommandGroup(replacing: .newItem) {}
            CommandMenu("Game") {
                Button("Play") {
                    appState.playTapped()
                }
                .keyboardShortcut("p", modifiers: [.command, .shift])
                .disabled(appState.gameIsRunning)

                Button("Stop Game") {
                    appState.stopGame()
                }
                .disabled(!appState.gameIsRunning)

                Divider()

                Button("Choose Game Folder…") {
                    appState.pickDumpFolderWithPanel()
                }
                .keyboardShortcut("o", modifiers: [.command])

                Button("Export Diagnostic Report") {
                    appState.exportDiagnosticReport()
                }
                .keyboardShortcut("d", modifiers: [.command, .shift])

                Button("Reset All Settings to Recommended") {
                    appState.resetAllToRecommended()
                }
            }
        }
    }
}
