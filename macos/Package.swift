// swift-tools-version: 6.0
import Foundation
import PackageDescription

// SwiftPM's Swift Build linker can stamp the deployment target into both
// LC_BUILD_VERSION fields. AppKit uses the linked SDK to select its controls.
// Keep the deployment target independent of the SDK selected by Xcode.
let minimumMacOS = "15.0"
let appLinkerSettings: [LinkerSetting] = {
    guard let sdk = ProcessInfo.processInfo.environment["SDKROOT"],
        let data = try? Data(contentsOf: URL(fileURLWithPath: sdk).appendingPathComponent("SDKSettings.json")),
        let settings = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
        let version = settings["Version"] as? String
    else { return [] }
    return [
        .unsafeFlags(
            ["-Xlinker", "-platform_version", "-Xlinker", "macos", "-Xlinker", minimumMacOS, "-Xlinker", version],
            .when(platforms: [.macOS]))
    ]
}()

let ui = Target.Dependency.product(name: "MisoMacUI", package: "MisoMacUI")
let sdk = Target.Dependency.product(name: "MisoSDK", package: "MisoSDK")
let dependencies = Target.Dependency.product(name: "Dependencies", package: "swift-dependencies")
let clocks = Target.Dependency.product(name: "Clocks", package: "swift-clocks")
let testSupport = Target.Dependency.product(name: "DependenciesTestSupport", package: "swift-dependencies")

let transcript = Target.Dependency.product(name: "MisoTranscript", package: "MisoTranscript")

let package = Package(
    name: "miso",
    platforms: [.macOS(minimumMacOS)],
    products: [
        .executable(name: "miso", targets: ["MisoApp"]),
        .executable(name: "pixelbook", targets: ["Pixelbook"]),
    ],
    dependencies: [
        .package(path: "Packages/MisoMacUI"),
        .package(path: "Packages/MisoTranscript"),
        .package(path: "Packages/MarkdownBlocks"),
        .package(path: "Packages/SourceHighlights"),
        .package(path: "Packages/MisoUpdates"),
        .package(path: "Packages/MisoSDK"),
        .package(url: "https://github.com/pointfreeco/swift-dependencies", exact: "1.12.0"),
        .package(url: "https://github.com/pointfreeco/swift-clocks", exact: "1.0.6"),
    ],
    targets: [
        .target(
            name: "MisoClient",
            dependencies: [
                ui, dependencies, .product(name: "MarkdownBlocks", package: "MarkdownBlocks"),
                .product(name: "SourceHighlights", package: "SourceHighlights"),
            ]),
        .target(
            name: "MisoLive", dependencies: ["MisoClient", ui, sdk, dependencies]),
        .executableTarget(
            name: "MisoApp",
            dependencies: [
                "MisoClient", "MisoLive", .product(name: "MisoUpdates", package: "MisoUpdates"),
            ],
            linkerSettings: appLinkerSettings + [
                .unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks"])
            ]),
        .target(
            name: "MisoFixtures", dependencies: ["MisoClient"]),
        .executableTarget(
            name: "Pixelbook", dependencies: ["MisoClient", "MisoFixtures", ui, transcript],
            linkerSettings: appLinkerSettings
        ),
        .testTarget(
            name: "MisoClientTests",
            dependencies: ["MisoClient", "MisoFixtures", ui, dependencies, clocks, testSupport]),
        .testTarget(
            name: "MisoLiveTests",
            dependencies: [
                "MisoLive", "MisoClient", "MisoFixtures", ui, sdk, dependencies, clocks, testSupport,
            ]),
        .testTarget(
            name: "PixelbookTests",
            dependencies: [
                "Pixelbook", "MisoClient", "MisoFixtures", "MisoLive", ui, sdk, transcript,
                dependencies, clocks, testSupport,
            ]),
    ]
)
