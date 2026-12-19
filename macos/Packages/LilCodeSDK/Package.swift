// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "LilCodeSDK",
    platforms: [.macOS(.v15)],
    products: [.library(name: "LilCodeSDK", targets: ["LilCodeSDK"])],
    dependencies: [
        .package(url: "https://github.com/apple/swift-openapi-generator.git", exact: "1.14.4"),
        .package(url: "https://github.com/apple/swift-openapi-runtime.git", exact: "1.13.4"),
        .package(url: "https://github.com/apple/swift-http-types.git", exact: "1.9.0"),
    ],
    targets: [
        .target(
            name: "LilCodeSDK",
            dependencies: [
                .product(name: "OpenAPIRuntime", package: "swift-openapi-runtime"),
                .product(name: "HTTPTypes", package: "swift-http-types"),
            ],
            plugins: [.plugin(name: "OpenAPIGenerator", package: "swift-openapi-generator")]),
        .testTarget(
            name: "LilCodeSDKTests",
            dependencies: [
                "LilCodeSDK",
                .product(name: "OpenAPIRuntime", package: "swift-openapi-runtime"),
                .product(name: "HTTPTypes", package: "swift-http-types"),
            ]),
    ]
)
