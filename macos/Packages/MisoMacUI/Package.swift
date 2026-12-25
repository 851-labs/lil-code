// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "MisoMacUI",
    platforms: [.macOS(.v15)],
    products: [.library(name: "MisoMacUI", targets: ["MisoMacUI"])],
    targets: [
        .target(name: "MisoMacUI", resources: [.process("Resources")]),
        .testTarget(name: "MisoMacUITests", dependencies: ["MisoMacUI"]),
    ]
)
