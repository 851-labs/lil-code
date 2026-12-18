// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "LilCodeTranscript",
    platforms: [.macOS(.v15)],
    products: [.library(name: "LilCodeTranscript", targets: ["LilCodeTranscript"])],
    dependencies: [
        .package(path: "../MarkdownBlocks"),
        .package(path: "../SourceHighlights"),
    ],
    targets: [
        .target(name: "LilCodeTranscript", dependencies: ["MarkdownBlocks", "SourceHighlights"]),
        .testTarget(name: "LilCodeTranscriptTests", dependencies: ["LilCodeTranscript"]),
    ]
)
