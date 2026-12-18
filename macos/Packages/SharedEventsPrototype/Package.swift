// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "SharedEventsPrototype",
    platforms: [.macOS(.v15)],
    dependencies: [.package(path: "../LilCodeUI")],
    targets: [
        .target(name: "SharedEventsPrototype"),
        .testTarget(
            name: "SharedEventsPrototypeTests",
            dependencies: ["SharedEventsPrototype", "LilCodeUI"]),
    ]
)
