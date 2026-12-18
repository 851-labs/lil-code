// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "LilCodeTranscript",
    platforms: [.macOS(.v15)],
    products: [.library(name: "LilCodeTranscript", targets: ["LilCodeTranscript"])],
    dependencies: [
        .package(path: "../MarkdownBlocks"),
        .package(path: "../RuneHighlights"),
    ],
    targets: [
        .target(name: "LilCodeTranscript", dependencies: ["MarkdownBlocks", "RuneHighlights"]),
        .testTarget(name: "LilCodeTranscriptTests", dependencies: ["LilCodeTranscript"]),
    ]
)
