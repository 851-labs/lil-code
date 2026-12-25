// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "MisoUpdates",
    platforms: [.macOS(.v15)],
    products: [.library(name: "MisoUpdates", targets: ["MisoUpdates"])],
    dependencies: [
        .package(url: "https://github.com/sparkle-project/Sparkle.git", exact: "2.11.0")
    ],
    targets: [
        .target(
            name: "MisoUpdates", dependencies: [.product(name: "Sparkle", package: "Sparkle")]),
        .testTarget(name: "MisoUpdatesTests", dependencies: ["MisoUpdates"]),
    ]
)
