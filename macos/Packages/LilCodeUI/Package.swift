// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "LilCodeUI",
    platforms: [.macOS(.v15)],
    products: [.library(name: "LilCodeUI", targets: ["LilCodeUI"])],
    targets: [
        .target(name: "LilCodeUI", resources: [.process("Resources")]),
        .testTarget(name: "LilCodeUITests", dependencies: ["LilCodeUI"]),
    ]
)
