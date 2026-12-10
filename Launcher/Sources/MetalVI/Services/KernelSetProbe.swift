import Foundation
import Metal

/// Whether this Mac's Metal accepts a folder of prebuilt hand-written kernels
/// (`*.compute.metallib`, what `XH_GPU_METALLIB_DIR` names). A library built for a newer
/// macOS than the one running is refused by `newLibraryWithData`, and the runtime then
/// skips every draw of that program; the launcher asks Metal once per folder before a
/// start and leaves the folder out when it is refused.
enum KernelSetProbe {
    private static let lock = NSLock()
    private static var results: [String: String?] = [:]
    private static var lastRefusal: (folder: String, reason: String)?

    /// nil: Metal loads the folder's first kernel (or the folder holds none). Otherwise
    /// Metal's own message.
    static func refusal(folder: String) -> String? {
        lock.lock()
        if let known = results[folder] {
            lock.unlock()
            return known
        }
        lock.unlock()
        let reason = check(folder: folder)
        lock.lock()
        results[folder] = reason
        if let reason { lastRefusal = (folder, reason) }
        lock.unlock()
        return reason
    }

    /// The last folder Metal refused in this process, and why.
    static var lastRefused: (folder: String, reason: String)? {
        lock.lock(); defer { lock.unlock() }
        return lastRefusal
    }

    private static func check(folder: String) -> String? {
        let fm = FileManager.default
        guard let name = (try? fm.contentsOfDirectory(atPath: folder))?
            .sorted()
            .first(where: { $0.hasSuffix(".compute.metallib") }) else { return nil }
        guard let device = MTLCreateSystemDefaultDevice() else { return "No Metal device." }
        let url = URL(fileURLWithPath: folder).appendingPathComponent(name)
        guard let data = try? Data(contentsOf: url) else { return "\(name) could not be read." }
        let dispatch = data.withUnsafeBytes { DispatchData(bytes: $0) }
        do {
            _ = try device.makeLibrary(data: dispatch as __DispatchData)
            return nil
        } catch {
            return error.localizedDescription
        }
    }
}
