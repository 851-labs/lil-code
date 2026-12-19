// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "LilCodeUpdates",
    platforms: [.macOS(.v15)],
    products: [.library(name: "LilCodeUpdates", targets: ["LilCodeUpdates"])],
    dependencies: [
        .package(url: "https://github.com/sparkle-project/Sparkle.git", exact: "2.11.0")
    ],
    targets: [
        .target(
            name: "LilCodeUpdates", dependencies: [.product(name: "Sparkle", package: "Sparkle")]),
        .testTarget(name: "LilCodeUpdatesTests", dependencies: ["LilCodeUpdates"]),
    ]
)
