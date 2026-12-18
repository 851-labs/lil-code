// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "RuneHighlights",
    platforms: [.macOS(.v15)],
    products: [.library(name: "RuneHighlights", targets: ["RuneHighlights"])],
    targets: [
        .target(name: "RuneHighlights"),
        .testTarget(name: "RuneHighlightsTests", dependencies: ["RuneHighlights"]),
    ]
)
