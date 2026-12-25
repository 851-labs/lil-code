// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "MisoTranscript",
    platforms: [.macOS(.v15)],
    products: [.library(name: "MisoTranscript", targets: ["MisoTranscript"])],
    dependencies: [
        .package(path: "../MarkdownBlocks"),
        .package(path: "../SourceHighlights"),
    ],
    targets: [
        .target(name: "MisoTranscript", dependencies: ["MarkdownBlocks", "SourceHighlights"]),
        .testTarget(name: "MisoTranscriptTests", dependencies: ["MisoTranscript"]),
    ]
)
