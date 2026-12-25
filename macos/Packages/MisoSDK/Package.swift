// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "MisoSDK",
    platforms: [.macOS(.v15)],
    products: [.library(name: "MisoSDK", targets: ["MisoSDK"])],
    dependencies: [
        .package(url: "https://github.com/apple/swift-openapi-generator.git", exact: "1.14.4"),
        .package(url: "https://github.com/apple/swift-openapi-runtime.git", exact: "1.13.4"),
        .package(url: "https://github.com/apple/swift-http-types.git", exact: "1.9.0"),
    ],
    targets: [
        .target(
            name: "MisoSDK",
            dependencies: [
                .product(name: "OpenAPIRuntime", package: "swift-openapi-runtime"),
                .product(name: "HTTPTypes", package: "swift-http-types"),
            ],
            plugins: [.plugin(name: "OpenAPIGenerator", package: "swift-openapi-generator")]),
        .testTarget(
            name: "MisoSDKTests",
            dependencies: [
                "MisoSDK",
                .product(name: "OpenAPIRuntime", package: "swift-openapi-runtime"),
                .product(name: "HTTPTypes", package: "swift-http-types"),
            ]),
    ]
)
