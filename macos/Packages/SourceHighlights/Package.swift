// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "SourceHighlights",
    platforms: [.macOS(.v15)],
    products: [.library(name: "SourceHighlights", targets: ["SourceHighlights"])],
    targets: [
        .target(name: "SourceHighlights"),
        .testTarget(name: "SourceHighlightsTests", dependencies: ["SourceHighlights"]),
    ]
)
