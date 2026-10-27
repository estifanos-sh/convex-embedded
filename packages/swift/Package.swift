// swift-tools-version: 5.10

import PackageDescription

// In a checkout `ConvexEmbedded.xcframework` links to the one `node tools/build.ts mobile ios`
// writes under `packages/embedded/native/apple`; the released package, which
// `node tools/build.ts mobile ios --release <version> <dir>` writes, names it zipped by its URL
// and checksum.
//
// The `PackConvexEmbedded` build tool plugin packs the application's Convex functions into the
// app's bundle as `convex-embedded.pack/`, the pack `EmbeddedStore.open(name:)` names; the
// `GenerateConvexEmbedded` command plugin writes the files the bundler generates beside them.
let package = Package(
  name: "ConvexMobile",
  platforms: [.iOS(.v15)],
  products: [
    .library(name: "ConvexMobile", targets: ["ConvexMobile"]),
    .plugin(name: "PackConvexEmbedded", targets: ["PackConvexEmbedded"]),
    .plugin(name: "GenerateConvexEmbedded", targets: ["GenerateConvexEmbedded"]),
  ],
  targets: [
    .binaryTarget(name: "ConvexEmbeddedHost", path: "ConvexEmbedded.xcframework"),
    .target(name: "ConvexMobile", dependencies: ["ConvexEmbeddedHost"]),
    .plugin(name: "PackConvexEmbedded", capability: .buildTool(), exclude: ["pack.ts"]),
    .plugin(
      name: "GenerateConvexEmbedded",
      capability: .command(
        intent: .custom(
          verb: "generate-convex-embedded",
          description: "Write the files the bundler generates beside the Convex functions"),
        permissions: [
          .writeToPackageDirectory(
            reason: "Writes embedded.generated.ts, embeddedSearch.ts and embeddedTransport/")
        ]),
      exclude: ["generate.ts"]),
  ]
)
