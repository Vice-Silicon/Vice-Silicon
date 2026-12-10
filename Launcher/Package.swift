// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "MetalVI",
    platforms: [
        .macOS(.v15)
    ],
    products: [
        .executable(name: "MetalVI", targets: ["MetalVI"])
    ],
    targets: [
        .executableTarget(
            name: "MetalVI",
            path: "Sources/MetalVI",
            swiftSettings: [
                .swiftLanguageMode(.v5)
            ]
        ),
        .testTarget(
            name: "MetalVITests",
            dependencies: ["MetalVI"],
            path: "Tests/MetalVITests",
            swiftSettings: [
                .swiftLanguageMode(.v5)
            ]
        )
    ]
)
