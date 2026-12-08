// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "KeyPopApp",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(name: "KeyPopApp", path: "Sources/KeyPopApp")
    ]
)
