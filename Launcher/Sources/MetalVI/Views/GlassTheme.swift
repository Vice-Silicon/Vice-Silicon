import SwiftUI
import AppKit

/// Drop-in replacement for `@State` that wraps `SwiftUI.State` directly without
/// requiring Xcode's external `SwiftUIMacros` compiler plugin under CommandLineTools.
@propertyWrapper
struct ViewState<Value>: DynamicProperty {
    private var storage: SwiftUI.State<Value>

    init(wrappedValue: Value) {
        self.storage = SwiftUI.State(initialValue: wrappedValue)
    }

    var wrappedValue: Value {
        get { storage.wrappedValue }
        nonmutating set { storage.wrappedValue = newValue }
    }

    var projectedValue: Binding<Value> {
        storage.projectedValue
    }
}

enum VicePalette {
    static let magenta = Color(red: 1.0, green: 0.23, blue: 0.60)
    static let cyan = Color(red: 0.0, green: 0.88, blue: 1.0)
    static let amber = Color(red: 1.0, green: 0.68, blue: 0.24)
    static let emerald = Color(red: 0.20, green: 0.90, blue: 0.62)
    static let crimson = Color(red: 1.0, green: 0.34, blue: 0.42)
    static let deepNight = Color(red: 0.05, green: 0.06, blue: 0.11)

    static let playGradient = LinearGradient(
        colors: [
            Color(red: 1.0, green: 0.22, blue: 0.56),
            Color(red: 0.98, green: 0.42, blue: 0.32),
            Color(red: 0.95, green: 0.65, blue: 0.24)
        ],
        startPoint: .topLeading,
        endPoint: .bottomTrailing
    )

    static let accentGradient = LinearGradient(
        colors: [magenta, cyan],
        startPoint: .topLeading,
        endPoint: .bottomTrailing
    )

    static let glassRimGradient = LinearGradient(
        colors: [
            Color.white.opacity(0.32),
            Color.white.opacity(0.09),
            Color.white.opacity(0.04),
            Color.white.opacity(0.16)
        ],
        startPoint: .topLeading,
        endPoint: .bottomTrailing
    )
}

struct VisualEffectBackdrop: NSViewRepresentable {
    var material: NSVisualEffectView.Material = .hudWindow
    var blendingMode: NSVisualEffectView.BlendingMode = .behindWindow

    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = material
        view.blendingMode = blendingMode
        view.state = .active
        view.isEmphasized = true
        return view
    }

    func updateNSView(_ nsView: NSVisualEffectView, context: Context) {
        nsView.material = material
        nsView.blendingMode = blendingMode
    }
}

struct GlassCardModifier: ViewModifier {
    var cornerRadius: CGFloat = 20
    var tintOpacity: Double = 0.26
    var interactive: Bool = false

    func body(content: Content) -> some View {
        if #available(macOS 26.0, *) {
            content
                .background(
                    RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                        .fill(Color.black.opacity(tintOpacity))
                )
                .glassEffect(
                    interactive ? .regular.interactive() : .regular,
                    in: .rect(cornerRadius: cornerRadius)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                        .strokeBorder(VicePalette.glassRimGradient, lineWidth: 1)
                )
                .shadow(color: .black.opacity(0.28), radius: 16, x: 0, y: 8)
        } else {
            content
                .background(
                    ZStack {
                        RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                            .fill(.ultraThinMaterial)
                        RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                            .fill(Color.black.opacity(tintOpacity))
                    }
                )
                .overlay(
                    RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                        .strokeBorder(VicePalette.glassRimGradient, lineWidth: 1)
                )
                .shadow(color: .black.opacity(0.28), radius: 16, x: 0, y: 8)
        }
    }
}

extension View {
    func glassCard(cornerRadius: CGFloat = 20, tintOpacity: Double = 0.26, interactive: Bool = false) -> some View {
        modifier(GlassCardModifier(cornerRadius: cornerRadius, tintOpacity: tintOpacity, interactive: interactive))
    }
}

struct NeonPlayButtonStyle: ButtonStyle {
    var disabled: Bool = false
    @ViewState private var isHovered = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .padding(.horizontal, 28)
            .padding(.vertical, 14)
            .background(
                ZStack {
                    if disabled {
                        Capsule()
                            .fill(Color.white.opacity(0.10))
                    } else {
                        Capsule()
                            .fill(VicePalette.playGradient)
                            .overlay(
                                Capsule()
                                    .fill(
                                        LinearGradient(
                                            colors: [Color.white.opacity(0.35), Color.clear],
                                            startPoint: .top,
                                            endPoint: .center
                                        )
                                    )
                            )
                    }
                }
            )
            .overlay(
                Capsule()
                    .strokeBorder(Color.white.opacity(disabled ? 0.14 : 0.45), lineWidth: 1)
            )
            .shadow(
                color: disabled ? .clear : VicePalette.magenta.opacity(isHovered ? 0.65 : 0.40),
                radius: isHovered ? 24 : 14,
                x: 0,
                y: 6
            )
            .scaleEffect(configuration.isPressed ? 0.97 : (isHovered && !disabled ? 1.02 : 1.0))
            .animation(.spring(response: 0.22, dampingFraction: 0.72), value: configuration.isPressed)
            .animation(.easeOut(duration: 0.18), value: isHovered)
            .onHover { isHovered = $0 }
    }
}

struct GlassActionButtonStyle: ButtonStyle {
    var tint: Color = .white
    @ViewState private var isHovered = false

    func makeBody(configuration: Configuration) -> some View {
        let base = configuration.label
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .background(
                Capsule()
                    .fill(tint.opacity(isHovered ? 0.20 : 0.12))
            )
            .overlay(
                Capsule()
                    .strokeBorder(
                        LinearGradient(
                            colors: [tint.opacity(0.45), tint.opacity(0.14)],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        lineWidth: 1
                    )
            )
            .scaleEffect(configuration.isPressed ? 0.97 : 1.0)
            .animation(.spring(response: 0.2, dampingFraction: 0.75), value: configuration.isPressed)
            .onHover { isHovered = $0 }

        if #available(macOS 26.0, *) {
            base.glassEffect(.regular.interactive(), in: .capsule)
        } else {
            base
        }
    }
}

struct PillBadge: View {
    let text: String
    var color: Color = .white
    var icon: String? = nil

    var body: some View {
        HStack(spacing: 4) {
            if let icon {
                Image(systemName: icon)
                    .font(.system(size: 10, weight: .semibold))
            }
            Text(text)
                .font(.system(size: 10.5, weight: .semibold, design: .rounded))
                .lineLimit(1)
        }
        .foregroundStyle(color)
        .padding(.horizontal, 9)
        .padding(.vertical, 4)
        .background(
            Capsule()
                .fill(Color.black.opacity(0.48))
                .overlay(Capsule().fill(color.opacity(0.18)))
                .overlay(Capsule().strokeBorder(color.opacity(0.40), lineWidth: 0.9))
        )
    }
}

struct FlowLayout: Layout {
    var spacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxWidth = proposal.width ?? .infinity
        var x: CGFloat = 0
        var y: CGFloat = 0
        var rowHeight: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > 0 && x + size.width > maxWidth {
                x = 0
                y += rowHeight + spacing
                rowHeight = 0
            }
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }
        return CGSize(width: maxWidth.isFinite ? maxWidth : x, height: y + rowHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX
        var y = bounds.minY
        var rowHeight: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > bounds.minX && x + size.width > bounds.maxX {
                x = bounds.minX
                y += rowHeight + spacing
                rowHeight = 0
            }
            subview.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(size))
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }
    }
}

struct AmbientBackdropView: View {
    let splashImage: NSImage?

    var body: some View {
        GeometryReader { geo in
            ZStack {
                VisualEffectBackdrop(material: .hudWindow, blendingMode: .behindWindow)

                if let splashImage {
                    Image(nsImage: splashImage)
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                        .frame(width: geo.size.width, height: geo.size.height)
                        .clipped()
                        .blur(radius: 42)
                        .opacity(0.28)
                        .saturation(1.25)
                        .allowsHitTesting(false)
                }

                // Vice ambient corner glows
                RadialGradient(
                    colors: [VicePalette.magenta.opacity(0.22), .clear],
                    center: .topTrailing,
                    startRadius: 10,
                    endRadius: 520
                )
                .allowsHitTesting(false)

                RadialGradient(
                    colors: [VicePalette.cyan.opacity(0.16), .clear],
                    center: .bottomLeading,
                    startRadius: 10,
                    endRadius: 540
                )
                .allowsHitTesting(false)

                LinearGradient(
                    colors: [
                        VicePalette.deepNight.opacity(0.58),
                        VicePalette.deepNight.opacity(0.76)
                    ],
                    startPoint: .top,
                    endPoint: .bottom
                )
                .allowsHitTesting(false)
            }
            .frame(width: geo.size.width, height: geo.size.height)
            .clipped()
        }
        .ignoresSafeArea()
    }
}
