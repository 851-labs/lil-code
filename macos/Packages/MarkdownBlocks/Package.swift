// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "MarkdownBlocks",
    platforms: [.macOS(.v15)],
    products: [.library(name: "MarkdownBlocks", targets: ["MarkdownBlocks"])],
    targets: [
        .target(name: "CMD4C", exclude: ["LICENSE.md"]),
        .target(name: "MarkdownBlocks", dependencies: ["CMD4C"]),
        .testTarget(name: "MarkdownBlocksTests", dependencies: ["MarkdownBlocks"]),
    ]
)
