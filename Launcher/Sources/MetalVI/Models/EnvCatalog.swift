import Foundation

enum EnvCategory: String, CaseIterable, Identifiable, Codable {
    case displayGraphics = "Display & Graphics"
    case lightingRT = "Ray Tracing & Lighting"
    case gpuShaders = "GPU & Shaders"
    case memoryPacing = "Memory & Pacing"
    case audioInterface = "Audio & Interface"
    case diagnostics = "Diagnostics & Capture"

    var id: String { rawValue }

    var icon: String {
        switch self {
        case .displayGraphics: return "display"
        case .lightingRT: return "sun.max.trianglebadge.exclamationmark"
        case .gpuShaders: return "cpu.fill"
        case .memoryPacing: return "memorychip"
        case .audioInterface: return "speaker.wave.2.fill"
        case .diagnostics: return "waveform.path.ecg"
        }
    }
}

struct EnvOption: Identifiable, Hashable {
    let value: String
    let label: String
    var id: String { value }
}

enum EnvControlType {
    case toggle(onValue: String = "1", offValue: String = "0")
    case picker([EnvOption])
    case slider(min: Double, max: Double, step: Double, unit: String, isInt: Bool)
    case text(placeholder: String)
    /// The render scale: a slider in percent of the chosen screen resolution that shows the
    /// size rendered inside.
    case renderScale
}

struct EnvVarDefinition: Identifiable {
    let key: String
    let title: String
    let oneLiner: String
    let category: EnvCategory
    let control: EnvControlType
    let recommendedValue: String
    let recommendedLabel: String
    let isAdvanced: Bool
    /// If true and value is empty, the variable is omitted from the process environment.
    let omitWhenEmpty: Bool

    var id: String { key }

    init(
        key: String,
        title: String,
        oneLiner: String,
        category: EnvCategory,
        control: EnvControlType,
        recommendedValue: String,
        recommendedLabel: String? = nil,
        isAdvanced: Bool = false,
        omitWhenEmpty: Bool = false
    ) {
        self.key = key
        self.title = title
        self.oneLiner = oneLiner
        self.category = category
        self.control = control
        self.recommendedValue = recommendedValue
        self.recommendedLabel = recommendedLabel ?? Self.autoLabel(for: recommendedValue, control: control)
        self.isAdvanced = isAdvanced
        self.omitWhenEmpty = omitWhenEmpty
    }

    private static func autoLabel(for value: String, control: EnvControlType) -> String {
        switch control {
        case .toggle(let onVal, _):
            return value == onVal ? "On (\(value))" : "Off (\(value))"
        case .picker(let opts):
            return opts.first(where: { $0.value == value })?.label ?? (value.isEmpty ? "Default" : value)
        case .slider(_, _, _, let unit, _):
            return unit.isEmpty ? value : "\(value) \(unit)"
        case .text:
            return value.isEmpty ? "Unset" : value
        case .renderScale:
            return "\(Int((DisplayInfo.renderScale(value) * 100).rounded()))%"
        }
    }
}

struct LauncherPreset: Identifiable {
    let id: String
    let name: String
    let subtitle: String
    let icon: String
    let renderMode: RenderMode
    let overrides: [String: String]
}

enum EnvCatalog {
    static let all: [EnvVarDefinition] = [
        // MARK: - Display & Graphics
        EnvVarDefinition(
            key: "XH_TITLE_OUTPUT",
            title: "Screen Resolution",
            oneLiner: "The size of the game's picture. Automatic takes this Mac's screen shape, so full screen is filled without bars.",
            category: .displayGraphics,
            control: .picker(DisplayInfo.outputOptions),
            recommendedValue: MemoryDefaults.titleOutput,
            recommendedLabel: MacInfo.hasSixteenGBOrLess ? "1280x720" : "Automatic",
            isAdvanced: false,
            omitWhenEmpty: true
        ),
        EnvVarDefinition(
            key: "XH_WINDOW_MODE",
            title: "Window Mode",
            oneLiner: "A window, or macOS full screen (Ctrl-Cmd-F switches while playing).",
            category: .displayGraphics,
            control: .picker([
                EnvOption(value: "window", label: "Window"),
                EnvOption(value: "fullscreen", label: "Full Screen")
            ]),
            recommendedValue: "window",
            recommendedLabel: "Window",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_TITLE_RENDER_SCALE",
            title: "Render Scale",
            oneLiner: "The size rendered inside, as a share of the screen resolution; the upscaler brings it up to it.",
            category: .displayGraphics,
            control: .renderScale,
            recommendedValue: MemoryDefaults.renderScale,
            recommendedLabel: MacInfo.hasSixteenGBOrLess ? "67%" : "44%",
            isAdvanced: false,
            omitWhenEmpty: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_TEXTURE_MAX",
            title: "Texture Resolution Cap",
            oneLiner: "Maximum mip dimension kept for streamed game textures.",
            category: .displayGraphics,
            control: .picker([
                EnvOption(value: "64", label: "64x (Ultra Low)"),
                EnvOption(value: "128", label: "128x (Low)"),
                EnvOption(value: "256", label: "256x (Balanced)"),
                EnvOption(value: "512", label: "512x (Sharp)"),
                EnvOption(value: "1024", label: "1024x (High)"),
                EnvOption(value: "2048", label: "2048x (Ultra)"),
                EnvOption(value: "", label: "Uncapped (Full)")
            ]),
            recommendedValue: MemoryDefaults.textureMax,
            recommendedLabel: "\(MemoryDefaults.textureMax)x",
            isAdvanced: false,
            omitWhenEmpty: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_UPSCALER",
            title: "MetalFX Upscaler",
            oneLiner: "On: MetalFX brings the render scale up to the screen resolution. Off: rendered at the screen resolution, untouched.",
            category: .displayGraphics,
            control: .picker([
                EnvOption(value: "metalfx", label: "MetalFX (On)"),
                EnvOption(value: "native", label: "Off — native resolution"),
                EnvOption(value: "off", label: "Bypass (diagnostic views)")
            ]),
            recommendedValue: "metalfx",
            recommendedLabel: "MetalFX",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_GPU_FRAMEGEN",
            title: "MetalFX Frame Generation",
            oneLiner: "Apple MetalFX 2x frame interpolation with HUD-clean overlay.",
            category: .displayGraphics,
            control: .picker([
                EnvOption(value: "off", label: "Off"),
                EnvOption(value: "metalfx", label: "MetalFX 2x (On)")
            ]),
            recommendedValue: MemoryDefaults.frameGen,
            recommendedLabel: MacInfo.hasSixteenGBOrLess ? "Off" : "MetalFX 2x",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_GPU_REMAKE_BACKGROUND",
            title: "Background Texture Remakes",
            oneLiner: "Textures the memory budget grows or shrinks are made and filled on worker threads; the old one is drawn until the new one is on the GPU.",
            category: .displayGraphics,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_FRAMEGEN_PACE",
            title: "Frame Gen Half-Frame Pacer",
            oneLiner: "Paces interpolated midpoint frames evenly (off presents immediately).",
            category: .displayGraphics,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_FRAMEGEN_MV_SCALE",
            title: "Frame Gen Motion Vector Scale",
            oneLiner: "Optional motion-vector multiplier override (sx,sy) for Frame Gen.",
            category: .displayGraphics,
            control: .text(placeholder: "Default (1.0,1.0)"),
            recommendedValue: "",
            recommendedLabel: "Default",
            isAdvanced: true,
            omitWhenEmpty: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_RT",
            title: "Metal Ray Tracing",
            oneLiner: "Runs Metal acceleration structures and hand-written ray tracers.",
            category: .displayGraphics,
            control: .picker([
                EnvOption(value: "metal", label: "Metal RT (On)"),
                EnvOption(value: "shadows", label: "Shadows only (stand-in indirect light)"),
                EnvOption(value: "off", label: "Off (Stand-in)")
            ]),
            recommendedValue: "metal",
            recommendedLabel: "Metal RT",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_CONSOLE_MODE",
            title: "Console Profile",
            oneLiner: "Console tier reported to the title (Series S vs Series X).",
            category: .displayGraphics,
            control: .picker([
                EnvOption(value: "0x60", label: "Series S (0x60)"),
                EnvOption(value: "0x64", label: "Series X (0x64)")
            ]),
            recommendedValue: MemoryDefaults.consoleMode,
            recommendedLabel: "Series S",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_GPU_HEAP_TEXTURE_MB",
            title: "Texture Pool Budget",
            oneLiner: "GPU memory budget in MB reserved for resident game textures.",
            category: .displayGraphics,
            control: .slider(min: 512, max: 6144, step: 128, unit: "MB", isInt: true),
            recommendedValue: MemoryDefaults.heapTextureMB,
            recommendedLabel: "\(MemoryDefaults.heapTextureMB) MB",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_GPU_TEXTURE_BY_USE",
            title: "Prioritize Drawn Textures",
            oneLiner: "Keeps actively drawn textures sharp while shrinking unused ones.",
            category: .displayGraphics,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),

        // MARK: - Ray Tracing & Lighting
        EnvVarDefinition(
            key: "XH_TITLE_GI",
            title: "Title RT GI & Volumetrics Tier",
            oneLiner: "Lowers the title's own RT GI screen probes & clip levels (saves ~3 ms).",
            category: .lightingRT,
            control: .picker([
                EnvOption(value: "p3,p4", label: "Low RT GI (p3,p4)"),
                EnvOption(value: "", label: "Title Default (Full)"),
                EnvOption(value: "p1,p2", label: "Balanced (p1,p2)"),
                EnvOption(value: "p3,p4,v1", label: "Low GI + Volumetrics")
            ]),
            recommendedValue: "p3,p4",
            recommendedLabel: "p3,p4",
            isAdvanced: true,
            omitWhenEmpty: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_LIT",
            title: "Lit Scene Renderer",
            oneLiner: "Displays the title's deferred lit scene instead of raw targets.",
            category: .lightingRT,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_LIT_SHOW",
            title: "Lit Output Source",
            oneLiner: "Chooses the title's full final picture or the host lit composite.",
            category: .lightingRT,
            control: .picker([
                EnvOption(value: "title", label: "Title Final (title)"),
                EnvOption(value: "", label: "Host Lit View")
            ]),
            recommendedValue: "title",
            recommendedLabel: "title",
            isAdvanced: true,
            omitWhenEmpty: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_LIT_OVER",
            title: "Lit Exposure Overdrive",
            oneLiner: "Upper tone-map ceiling used when displaying the lit scene.",
            category: .lightingRT,
            control: .slider(min: 4, max: 64, step: 2, unit: "", isInt: true),
            recommendedValue: "24",
            recommendedLabel: "24",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_LIT_DESTIPPLE",
            title: "Destipple Passes",
            oneLiner: "Filters dithered/stippled transparency artifacts in lit output.",
            category: .lightingRT,
            control: .picker([
                EnvOption(value: "0", label: "0 (Off)"),
                EnvOption(value: "1", label: "1 Pass"),
                EnvOption(value: "2", label: "2 Passes"),
                EnvOption(value: "3", label: "3 Passes")
            ]),
            recommendedValue: "2",
            recommendedLabel: "2 Passes",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_EMPTY_BVH",
            title: "Empty BVH Fallback",
            oneLiner: "Provides an empty acceleration structure when ray tracing is inactive.",
            category: .lightingRT,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_AMBIENT_SKIPPED",
            title: "Ambient Fill on Skipped Passes",
            oneLiner: "Adds stand-in ambient light when RT lighting passes are skipped.",
            category: .lightingRT,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_RT_RESOLVE",
            title: "Ray Tracing Resolve",
            oneLiner: "Runs CS_RaytracingResolve hit-shading dispatches (follows RT).",
            category: .lightingRT,
            control: .picker([
                EnvOption(value: "", label: "Auto (Follows RT)"),
                EnvOption(value: "1", label: "Force On"),
                EnvOption(value: "0", label: "Force Off")
            ]),
            recommendedValue: "",
            recommendedLabel: "Auto",
            isAdvanced: true,
            omitWhenEmpty: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_AMBIENT",
            title: "Stand-in Ambient Level",
            oneLiner: "Overrides stand-in indirect lighting level when RT is turned off.",
            category: .lightingRT,
            control: .text(placeholder: "Auto (e.g. 0.8 or constant:0.5)"),
            recommendedValue: "",
            recommendedLabel: "Auto",
            isAdvanced: true,
            omitWhenEmpty: true
        ),

        // MARK: - GPU & Shaders
        EnvVarDefinition(
            key: "XH_GPU_DRAWN_LIST",
            title: "Remember Drawn Materials",
            oneLiner: "Keeps a list of the materials drawn with and makes them while loading at the next start.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_GPU_FIRST_DRAW_ASYNC",
            title: "First Draws Off the Frame",
            oneLiner: "A material first seen in the world is made by a worker; it may appear a few frames late instead of stalling.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_GPU_DRAW_WAIT_FRAME_MS",
            title: "First-Draw Wait per Frame",
            oneLiner: "How long one frame may wait for materials being made before drawing without them.",
            category: .gpuShaders,
            control: .picker([
                EnvOption(value: "", label: "No limit per frame"),
                EnvOption(value: "25", label: "25 ms"),
                EnvOption(value: "50", label: "50 ms"),
                EnvOption(value: "100", label: "100 ms")
            ]),
            recommendedValue: "50",
            recommendedLabel: "50 ms",
            isAdvanced: true,
            omitWhenEmpty: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_URGENT_BOOST",
            title: "Boost Awaited Materials",
            oneLiner: "A worker making a material a draw waits for runs at a higher priority (needs the P/E QoS split).",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_SHADER_BACKEND",
            title: "Shader Compiler Backend",
            oneLiner: "Selects Apple Metal AIR translator backend for game shaders.",
            category: .gpuShaders,
            control: .picker([
                EnvOption(value: "air", label: "Metal AIR (air)"),
                EnvOption(value: "msl", label: "Metal Source (msl)")
            ]),
            recommendedValue: "air",
            recommendedLabel: "air",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_SHADER_CLAMP_LOADS",
            title: "Clamped Compute Buffer Loads",
            oneLiner: "Uses faster bit-identical clamped loads in translated compute shaders.",
            category: .gpuShaders,
            control: .text(placeholder: "all,-CS_RaytracingResolve,-CS_DummyResolve"),
            recommendedValue: "all,-CS_RaytracingResolve,-CS_DummyResolve",
            recommendedLabel: "play.sh spec",
            isAdvanced: true,
            omitWhenEmpty: true
        ),
        EnvVarDefinition(
            key: "XH_SHADER_SQUARE_PLAIN",
            title: "Plain x*x Draw Products",
            oneLiner: "Compiles x*x as a plain product in draw stages for faster GPU frames.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_DIRECT_BIND",
            title: "Direct Bind",
            oneLiner: "Reads the title's view records directly. Stage 2 draws water; Stage 3 is faster but draws no water yet.",
            category: .gpuShaders,
            control: .picker([
                EnvOption(value: "all", label: "Stage 2 (Recommended, water)"),
                EnvOption(value: "stage3", label: "Stage 3 (No water yet)"),
                EnvOption(value: "compute", label: "Compute Only"),
                EnvOption(value: "0", label: "Off (Mirror Heap)")
            ]),
            recommendedValue: "all",
            recommendedLabel: "Stage 2",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_TEXTURE_BACK",
            title: "Water the Game Can Read",
            oneLiner: "Copies the wave textures the GPU writes back into game memory, so the player swims.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_TEXTURE_BACK_XOR",
            title: "Water Maps in Render-Target Layout",
            oneLiner: "Also copies back the wave textures stored in the console's render-target tiling, which the open ocean needs.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_USE_NATIVE_METALLIB",
            title: "Hand-Written Metal Kernels (81)",
            oneLiner: "Uses 81 custom Metal kernels (auto-selects direct ABI when Stage 3 is on).",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_MESH_LINK",
            title: "Mesh-to-Pixel Shader Linking",
            oneLiner: "Links mesh shaders to pixel reads (fixes sideways-smeared vehicles).",
            category: .gpuShaders,
            control: .picker([
                EnvOption(value: "1", label: "All Meshes (1)"),
                EnvOption(value: "large", label: "Large Only"),
                EnvOption(value: "0", label: "Off (0)")
            ]),
            recommendedValue: "1",
            recommendedLabel: "All Meshes",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_BAKE_WAIT_DECORATIONS",
            title: "Wait for Decoration Pipelines",
            oneLiner: "Waits for decoration blend PSOs on first draw (fixes tattoos).",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_HEAP_ENTRY_AFTER_RESIDENCY",
            title: "Defer Heap Entries Until Resident",
            oneLiner: "Holds heap descriptor entries back until their texture is GPU-resident.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_WORKERS",
            title: "Shader Compiler Workers",
            oneLiner: "Parallel shader compile threads (4 runs cooler on fanless M4 Air).",
            category: .gpuShaders,
            control: .slider(min: 1, max: 16, step: 1, unit: "threads", isInt: true),
            recommendedValue: "4",
            recommendedLabel: "4 threads",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_ASYNC",
            title: "Async GPU Execution Queue",
            oneLiner: "Settles Metal command buffers asynchronously (24 runs keeps frames overlapped).",
            category: .gpuShaders,
            control: .picker([
                EnvOption(value: "24", label: "On — 24-Run Queue (M4 Air)"),
                EnvOption(value: "1", label: "On — 8-Run Queue (Standard)"),
                EnvOption(value: "0", label: "Off (Synchronous)")
            ]),
            recommendedValue: "24",
            recommendedLabel: "24 runs",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_RETIRE_SEQ",
            title: "Sequence-Gated Retirement",
            oneLiner: "Holds freed direct-bind IDs until all queued async GPU runs settle.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_CONSERVATIVE_MSAA",
            title: "4x MSAA Light-Proxy Batching",
            oneLiner: "Collapses 16 shifted conservative light-proxy draws into 4 MSAA draws.",
            category: .gpuShaders,
            control: .picker([
                EnvOption(value: "all", label: "All Eligible (all)"),
                EnvOption(value: "1", label: "Known Proxies (1)"),
                EnvOption(value: "0", label: "Off (0)")
            ]),
            recommendedValue: "all",
            recommendedLabel: "all",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_COPY_IN_COMPUTE",
            title: "Inline Compute Buffer Copies",
            oneLiner: "Runs <=64 KB buffer copies inside open compute passes without pass splits.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_FINGERPRINT_FAST",
            title: "8-Lane Fast Texture Hash",
            oneLiner: "Mixes CPU-looked texture bytes across 8 parallel lanes.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_FINGERPRINT_LOCKED",
            title: "Zero-Copy In-Place Texture Looks",
            oneLiner: "Hashes guest texture memory directly in place under VM read lock.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_KEPT_SLICE",
            title: "Amortized 1/8th Texture Sweep",
            oneLiner: "Walks 1/8th of non-event resident textures per frame to save CPU time.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_PIPELINE_ARCHIVE",
            title: "Compute Pipeline Archive",
            oneLiner: "Caches compute PSOs to disk to cut cold compile stalls (experimental).",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_DRAW_WAIT_MS",
            title: "Shader Compile Wait Cap",
            oneLiner: "Max milliseconds a draw waits for background PSO compilation.",
            category: .gpuShaders,
            control: .picker([
                EnvOption(value: "200", label: "200 ms (Smoother UI)"),
                EnvOption(value: "1000", label: "1000 ms"),
                EnvOption(value: "3000", label: "3000 ms (Complete Draws)")
            ]),
            recommendedValue: "200",
            recommendedLabel: "200 ms",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_ROOT_MAP",
            title: "GPU Root Mapping",
            oneLiner: "Maps D3D12 root signatures directly into Metal argument buffers.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_HEAP_MAKE_TEXTURES",
            title: "Heap Texture Creation",
            oneLiner: "Materializes textures directly from title descriptor heaps.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_HEAP_SCAN_CONSTANTS",
            title: "Scan Constants for Heaps",
            oneLiner: "Scans constant buffers for hidden heap texture references.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_HEAP_PIECES_LAZY",
            title: "Lazy Heap Pieces",
            oneLiner: "Defers building sub-resource texture pieces until first shader use.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_HEAP_TABLES_OWN",
            title: "Own Heap Descriptor Tables",
            oneLiner: "Tracks descriptor tables independently per heap allocation.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_HEAP_REGIONS",
            title: "Heap Sub-Regions",
            oneLiner: "Partitions GPU heaps into tracked regions to avoid full re-uploads.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_PRIVATE_TEXTURES",
            title: "Private GPU Textures",
            oneLiner: "Stores static textures in fast GPU-private Metal storage.",
            category: .gpuShaders,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_PRESENT_DRAIN",
            title: "Drain GPU on Present",
            oneLiner: "Waits for in-flight GPU work on Present. Off overlaps CPU & GPU frames: textures can flash black and objects pop.",
            category: .gpuShaders,
            control: .picker([
                EnvOption(value: "0", label: "Off — Frame Overlap (0)"),
                EnvOption(value: "1", label: "On — Full Drain (1)"),
                EnvOption(value: "", label: "Host Default")
            ]),
            recommendedValue: "1",
            recommendedLabel: "On (Full Drain)",
            isAdvanced: true,
            omitWhenEmpty: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_SKIP_SHADERS",
            title: "Skipped Shader Hashes",
            oneLiner: "Comma-separated faulty shader hashes bypassed during replay.",
            category: .gpuShaders,
            control: .text(placeholder: "hash1,hash2,..."),
            recommendedValue: "17af85f170e66f30,477b52e73ddeb6f2,8b437ab61d8008fe",
            recommendedLabel: "3 known hashes",
            isAdvanced: true,
            omitWhenEmpty: true
        ),

        // MARK: - Memory & Pacing
        EnvVarDefinition(
            key: "XH_CLOCK_PACE_MS",
            title: "Frame Pacing Target",
            oneLiner: "Most game time one frame may advance (100 ms keeps the world at real speed down to 10 FPS).",
            category: .memoryPacing,
            control: .picker([
                EnvOption(value: "100", label: "100 ms (world at real speed)"),
                EnvOption(value: "66", label: "66 ms"),
                EnvOption(value: "33", label: "33 ms (slow motion below 30 FPS)"),
                EnvOption(value: "25", label: "25 ms (~40 FPS)"),
                EnvOption(value: "16", label: "16 ms (~60 FPS)"),
                EnvOption(value: "0", label: "0 ms (Uncapped)")
            ]),
            recommendedValue: "100",
            recommendedLabel: "100 ms (real speed)",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_MEM_PIN",
            title: "Pin Touched RAM (mlock)",
            oneLiner: "Wires touched memory pages to stop 1–3s macOS compressor freezes.",
            category: .memoryPacing,
            control: .picker([
                EnvOption(value: "1", label: "On (Anonymous RAM)"),
                EnvOption(value: "all", label: "All (+ File Mappings)"),
                EnvOption(value: "0", label: "Off")
            ]),
            recommendedValue: "1",
            recommendedLabel: "On (1)",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_MEM_PIN_MAX_MB",
            title: "Memory Pin Cap",
            oneLiner: "Max MB of touched game memory wired in RAM before pinning stops.",
            category: .memoryPacing,
            control: .slider(min: 1000, max: 16000, step: 250, unit: "MB", isInt: true),
            recommendedValue: MemoryDefaults.pinMaxMB,
            recommendedLabel: "\(MemoryDefaults.pinMaxMB) MB",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_MEM_PIN_MS",
            title: "Memory Pin Scan Interval",
            oneLiner: "Milliseconds between background memory-pinning passes.",
            category: .memoryPacing,
            control: .picker([
                EnvOption(value: "100", label: "100 ms"),
                EnvOption(value: "250", label: "250 ms (Default)"),
                EnvOption(value: "500", label: "500 ms"),
                EnvOption(value: "1000", label: "1000 ms")
            ]),
            recommendedValue: "250",
            recommendedLabel: "250 ms",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_MEM_ARENA",
            title: "Unified Memory Arena",
            oneLiner: "Uses pooled memory arenas for lower fragmentation and overhead.",
            category: .memoryPacing,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_MEM_ARENA_RACE_BY_RANGE",
            title: "Arena Race Check by Range",
            oneLiner: "A new arena slab is dropped only if an invalidation overlaps it (loading-artwork flicker fix).",
            category: .memoryPacing,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_PAGE_SERVE_AT_BIND",
            title: "Serve Missing Pages at Bind",
            oneLiner: "A bind that finds no page-table entry has the arena publish it (loading-artwork flicker fix).",
            category: .memoryPacing,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_MEM_ARENA_HOLD_PINNED",
            title: "Hold Evicted Arena Slabs",
            oneLiner: "Keeps replaced GPU memory resident while the game's views still point into it. Off risks GPU page faults.",
            category: .memoryPacing,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_MEM_SPILL",
            title: "Memory Spill Protection",
            oneLiner: "Spills excess cold allocations safely under memory pressure.",
            category: .memoryPacing,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_MEM_DROP_FREE_PAGES",
            title: "Reclaim Free Guest Pages",
            oneLiner: "Returns pages on the game's free list to macOS (~1 GB saved).",
            category: .memoryPacing,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_MEM_FILE_BACKED",
            title: "File-Backed Streamed Pages",
            oneLiner: "Drops streamed texture RAM pages and re-reads from RPF if needed.",
            category: .memoryPacing,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_MEM_DROP_ZERO_TARGETS",
            title: "Drop Zeroed Render Targets",
            oneLiner: "Reclaims zero-filled render target memory (can darken textures).",
            category: .memoryPacing,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_QOS_SPLIT",
            title: "Apple Silicon P/E-Core QoS Split",
            oneLiner: "Pins GPU replay to P-cores while moving 60 guest threads to E-cores.",
            category: .memoryPacing,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_MEM_VM_SHORT_LOCK",
            title: "Short Reader/Writer VM Lock",
            oneLiner: "Uses a shared reader/writer VM lock for zero-copy in-place texture looks.",
            category: .memoryPacing,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_PATCH",
            title: "Static Instruction Patches",
            oneLiner: "Replaces untranslated instructions in-place instead of trap emulation.",
            category: .memoryPacing,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: true
        ),

        // MARK: - Audio & Interface
        EnvVarDefinition(
            key: "XH_AUDIO",
            title: "Game Audio",
            oneLiner: "Enables real-time audio output from the game engine.",
            category: .audioInterface,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_AUDIO_GAIN",
            title: "Audio Volume Gain",
            oneLiner: "Output volume multiplier (1.0 is default, lower to reduce loudness).",
            category: .audioInterface,
            control: .slider(min: 0.0, max: 2.0, step: 0.1, unit: "x", isInt: false),
            recommendedValue: "1.0",
            recommendedLabel: "1.0x",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_TITLE_HUD",
            title: "Live Title-Bar HUD",
            oneLiner: "Displays FPS, frame time, and GPU metrics in the game title bar.",
            category: .audioInterface,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "1",
            recommendedLabel: "On",
            isAdvanced: false
        ),
        EnvVarDefinition(
            key: "XH_WINDOW_NO_FOCUS",
            title: "Launch Without Stealing Focus",
            oneLiner: "Opens the game window in the background without taking focus.",
            category: .audioInterface,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),

        // MARK: - Diagnostics & Capture
        EnvVarDefinition(
            key: "XH_STATS",
            title: "Stats Log Interval",
            oneLiner: "Logs FPS, memory, and GPU counters every N seconds (0 = off).",
            category: .diagnostics,
            control: .picker([
                EnvOption(value: "0", label: "Off"),
                EnvOption(value: "2", label: "Every 2s"),
                EnvOption(value: "5", label: "Every 5s"),
                EnvOption(value: "10", label: "Every 10s")
            ]),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_PASS_TIMES",
            title: "Per-Pass GPU Timings",
            oneLiner: "Samples Metal GPU counters for every render and compute pass.",
            category: .diagnostics,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_TIMES",
            title: "Per-Program GPU Times (Slow)",
            oneLiner: "Splits encoders into separate command buffers after N seconds (disables async GPU).",
            category: .diagnostics,
            control: .picker([
                EnvOption(value: "", label: "Off"),
                EnvOption(value: "1", label: "After 1s"),
                EnvOption(value: "30", label: "After 30s"),
                EnvOption(value: "60", label: "After 60s")
            ]),
            recommendedValue: "",
            recommendedLabel: "Off",
            isAdvanced: true,
            omitWhenEmpty: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_LABELS",
            title: "Metal Debug Labels",
            oneLiner: "Attaches readable shader and pass labels to Metal encoders.",
            category: .diagnostics,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_ENCODER_STATUS",
            title: "Encoder Status Tracking",
            oneLiner: "Logs extra Metal command encoder error diagnostics on faults.",
            category: .diagnostics,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_TITLE_SHOT",
            title: "Pair Comparison Screenshots",
            oneLiner: "Saves side-by-side title vs host lit frames when capturing shots.",
            category: .diagnostics,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_GPU_FRAMEGEN_SHOT",
            title: "Capture Frame Gen Midpoints",
            oneLiner: "Saves fg-mid-<frame>.bmp interpolated frames alongside screenshots.",
            category: .diagnostics,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        ),
        EnvVarDefinition(
            key: "XH_DUMP_THREADS",
            title: "Dump Threads on Exit",
            oneLiner: "Writes all guest thread backtraces into the log when exiting.",
            category: .diagnostics,
            control: .toggle(onValue: "1", offValue: "0"),
            recommendedValue: "0",
            recommendedLabel: "Off",
            isAdvanced: true
        )
    ]

    static let byKey: [String: EnvVarDefinition] = Dictionary(uniqueKeysWithValues: all.map { ($0.key, $0) })

    static func recommendedValues() -> [String: String] {
        Dictionary(uniqueKeysWithValues: all.map { ($0.key, $0.recommendedValue) })
    }

    static let presets: [LauncherPreset] = [
        LauncherPreset(
            id: "m4_air_16gb",
            name: "M4 Air 16GB",
            subtitle: "44% render scale (854x480 at 1080p) → MetalFX • Metal RT • World at real speed",
            icon: "laptopcomputer",
            renderMode: .lit,
            overrides: [:]
        ),
        LauncherPreset(
            id: "flow_720",
            name: "Flow (1280x720 inside)",
            subtitle: "67% render scale → MetalFX • Metal RT • Clean picture, about 12 FPS standing, 8 walking",
            icon: "wind",
            renderMode: .lit,
            overrides: [
                "XH_TITLE_RENDER_SCALE": "0.6667",
                "XH_MEM_PIN_MAX_MB": "8000"
            ]
        ),
        LauncherPreset(
            id: "quality_756",
            name: "Quality (1344x756 inside)",
            subtitle: "70% render scale → MetalFX • Metal RT • The game's full indirect light",
            icon: "sparkles",
            renderMode: .lit,
            overrides: [
                "XH_TITLE_RENDER_SCALE": "0.70",
                "XH_TITLE_GI": "",
                "XH_MEM_PIN_MAX_MB": "8000"
            ]
        ),
        LauncherPreset(
            id: "m4_air_16gb_fg",
            name: "Fast + 2x Frame Gen",
            subtitle: "44% render scale + MetalFX frame interpolation • Splits the picture when driving",
            icon: "hare.fill",
            renderMode: .lit,
            overrides: [
                "XH_GPU_FRAMEGEN": "metalfx",
                "XH_GPU_UPSCALER": "metalfx",
                "XH_MEM_PIN_MAX_MB": "8000"
            ]
        ),
        LauncherPreset(
            id: "raw_fps_16gb",
            name: "Raw FPS (16 GB)",
            subtitle: "Ray-traced shadows only (stand-in indirect light) • 256x textures • No frame generation • Background texture remakes",
            icon: "speedometer",
            renderMode: .lit,
            overrides: [
                "XH_GPU_RT": "shadows",
                "XH_GPU_TEXTURE_MAX": "256",
                "XH_GPU_FRAMEGEN": "off",
                "XH_GPU_REMAKE_BACKGROUND": "1"
            ]
        ),
        LauncherPreset(
            id: "m4_air_16gb_768",
            name: "M4 Air 16GB (768x432 Max FPS)",
            subtitle: "40% render scale → MetalFX • Highest Open-City FPS",
            icon: "bolt.fill",
            renderMode: .lit,
            overrides: [
                "XH_TITLE_RENDER_SCALE": "0.4001"
            ]
        ),
        LauncherPreset(
            id: "diagnostic",
            name: "Developer Diagnostic Run",
            subtitle: "M4 Air 16GB + Stats every 5s + Per-Pass GPU Timings",
            icon: "waveform.path.ecg",
            renderMode: .lit,
            overrides: [
                "XH_STATS": "5",
                "XH_GPU_PASS_TIMES": "1",
                "XH_GPU_LABELS": "1",
                "XH_DUMP_THREADS": "1"
            ]
        ),
        LauncherPreset(
            id: "wireframe",
            name: "Fast Wireframe",
            subtitle: "Skips shading/RT/post for rapid geometry debugging",
            icon: "cube.transparent",
            renderMode: .wire,
            overrides: [
                "XH_GPU_RT": "off",
                "XH_GPU_UPSCALER": "off"
            ]
        )
    ]
}
