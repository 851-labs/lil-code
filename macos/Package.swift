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

let ui = Target.Dependency.product(name: "LilCodeUI", package: "LilCodeUI")
let sdk = Target.Dependency.product(name: "LilCodeSDK", package: "LilCodeSDK")
let dependencies = Target.Dependency.product(name: "Dependencies", package: "swift-dependencies")
let clocks = Target.Dependency.product(name: "Clocks", package: "swift-clocks")
let testSupport = Target.Dependency.product(name: "DependenciesTestSupport", package: "swift-dependencies")

let transcript = Target.Dependency.product(name: "LilCodeTranscript", package: "LilCodeTranscript")

let package = Package(
    name: "lil-code",
    platforms: [.macOS(minimumMacOS)],
    products: [
        .executable(name: "lil-code", targets: ["LilCodeApp"]),
        .executable(name: "pixelbook", targets: ["Pixelbook"]),
    ],
    dependencies: [
        .package(path: "Packages/LilCodeUI"),
        .package(path: "Packages/LilCodeTranscript"),
        .package(path: "Packages/MarkdownBlocks"),
        .package(path: "Packages/SourceHighlights"),
        .package(path: "Packages/LilCodeUpdates"),
        .package(path: "Packages/LilCodeSDK"),
        .package(url: "https://github.com/pointfreeco/swift-dependencies", exact: "1.12.0"),
        .package(url: "https://github.com/pointfreeco/swift-clocks", exact: "1.0.6"),
    ],
    targets: [
        .target(
            name: "LilCodeClient",
            dependencies: [
                ui, dependencies, .product(name: "MarkdownBlocks", package: "MarkdownBlocks"),
                .product(name: "SourceHighlights", package: "SourceHighlights"),
            ],
            path: "Sources/LilCode/Features"),
        .target(
            name: "LilCodeLive", dependencies: ["LilCodeClient", ui, sdk, dependencies],
            path: "Sources/LilCode/Live"),
        .executableTarget(
            name: "LilCodeApp",
            dependencies: [
                "LilCodeClient", "LilCodeLive", .product(name: "LilCodeUpdates", package: "LilCodeUpdates"),
            ],
            path: "Sources/LilCode",
            exclude: ["Features", "Live"],
            linkerSettings: appLinkerSettings + [
                .unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks"])
            ]),
        .target(
            name: "LilCodeFixtures", dependencies: ["LilCodeClient"],
            path: "Sources/Pixelbook/Fixtures"),
        .executableTarget(
            name: "Pixelbook", dependencies: ["LilCodeClient", "LilCodeFixtures", ui, transcript],
            exclude: ["Fixtures"],
            linkerSettings: appLinkerSettings
        ),
        .testTarget(
            name: "LilCodeClientTests",
            dependencies: ["LilCodeClient", "LilCodeFixtures", ui, dependencies, clocks, testSupport],
            path: "Tests/LilCode/Features"),
        .testTarget(
            name: "LilCodeLiveTests",
            dependencies: [
                "LilCodeLive", "LilCodeClient", "LilCodeFixtures", ui, sdk, dependencies, clocks, testSupport,
            ],
            path: "Tests/LilCode/Live"),
        .testTarget(
            name: "PixelbookTests",
            dependencies: [
                "Pixelbook", "LilCodeClient", "LilCodeFixtures", "LilCodeLive", ui, sdk, transcript,
                dependencies, clocks, testSupport,
            ],
            path: "Tests/Pixelbook"),
    ]
)
