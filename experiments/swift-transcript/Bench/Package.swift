// swift-tools-version: 6.0
import PackageDescription

let markdown: [Target.Dependency] = [
    .product(name: "MarkdownBlocks", package: "MarkdownBlocks"),
    .product(name: "SwiftMarkdown", package: "swift-transcript"),
]
let rune: [Target.Dependency] = [
    .product(name: "RuneHighlights", package: "RuneHighlights"),
    .product(name: "SwiftRune", package: "swift-transcript"),
]
let samples: [Target.Dependency] = [.product(name: "Corpus", package: "swift-transcript")]
let package = Package(
    name: "TranscriptBench",
    platforms: [.macOS(.v15)],
    dependencies: [
        .package(path: ".."),
        .package(path: "../../../macos/Packages/MarkdownBlocks"),
        .package(path: "../../../macos/Packages/RuneHighlights"),
    ],
    targets: [
        .target(name: "DisplayChecks", dependencies: markdown),
        .testTarget(name: "MarkdownParityTests", dependencies: markdown + ["DisplayChecks"]),
        .executableTarget(name: "CompareMarkdown", dependencies: markdown + samples + ["DisplayChecks"]),
        .executableTarget(name: "CheckRune", dependencies: rune),
        .executableTarget(name: "Measure", dependencies: markdown + rune + samples + ["DisplayChecks"]),
    ]
)
