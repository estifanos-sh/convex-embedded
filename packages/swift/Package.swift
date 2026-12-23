// swift-tools-version: 5.10

import PackageDescription

// docs/spec/runtime/swift.yaml, Linked, Plugins
let package = Package(
  name: "ConvexEmbedded",
  platforms: [.iOS("18.0")],
  products: [
    .library(name: "ConvexEmbedded", targets: ["ConvexEmbedded"]),
    .plugin(name: "PackConvexEmbedded", targets: ["PackConvexEmbedded"]),
    .plugin(name: "GenerateConvexEmbedded", targets: ["GenerateConvexEmbedded"]),
  ],
  targets: [
    .binaryTarget(name: "ConvexEmbeddedHost", path: "ConvexEmbedded.xcframework"),
    .target(
      name: "ConvexEmbedded", dependencies: ["ConvexEmbeddedHost"],
      linkerSettings: [.linkedLibrary("c++")]),
    .testTarget(name: "ConvexEmbeddedTests", dependencies: ["ConvexEmbedded"]),
    .plugin(name: "PackConvexEmbedded", capability: .buildTool()),
    .plugin(
      name: "GenerateConvexEmbedded",
      capability: .command(
        intent: .custom(
          verb: "generate-convex-embedded",
          description: "Write the files the bundler generates beside the Convex functions"),
        permissions: [
          .writeToPackageDirectory(
            reason: "Writes _embedded/")
        ])),
  ]
)
