// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "ComparePierre",
    platforms: [.macOS(.v15)],
    dependencies: [
        .package(path: ".."),
        .package(path: "../.."),
        .package(path: "../../../../macos/Packages/MarkdownBlocks"),
        .package(path: "../../../../macos/Packages/RuneHighlights"),
    ],
    targets: [
        .executableTarget(name: "Compare", dependencies: [
            .product(name: "SourceHighlights", package: "V2"),
            .product(name: "SwiftRune", package: "swift-transcript"),
            .product(name: "Corpus", package: "swift-transcript"),
            .product(name: "MarkdownBlocks", package: "MarkdownBlocks"),
            .product(name: "RuneHighlights", package: "RuneHighlights"),
        ]),
    ]
)
