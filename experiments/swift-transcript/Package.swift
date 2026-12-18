// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "SwiftTranscript",
    platforms: [.macOS(.v15)],
    products: [
        .library(name: "SwiftMarkdown", targets: ["SwiftMarkdown"]),
        .library(name: "SwiftRune", targets: ["SwiftRune"]),
    ],
    targets: [
        .target(name: "SwiftMarkdown"),
        .testTarget(name: "SwiftMarkdownTests", dependencies: ["SwiftMarkdown"]),
        .target(name: "SwiftRune"),
        .testTarget(name: "SwiftRuneTests", dependencies: ["SwiftRune"]),
    ]
)
