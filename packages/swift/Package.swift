// swift-tools-version: 5.10

import PackageDescription

// `ConvexEmbedded.xcframework` links to the one `node scripts/build.ts mobile ios` writes under
// `packages/embedded/native/apple`.
//
// The application's pack reaches the app's bundle by a Run Script build phase, before Copy Bundle
// Resources, running the packer Kotlin's Gradle plugin runs:
//
//     node <path to packages/kotlin>/gradle/pack.ts "$SRCROOT/<app root>" convex \
//       "$TARGET_BUILD_DIR/$UNLOCALIZED_RESOURCES_FOLDER_PATH" convex-embedded
//
// which writes `convex-embedded.pack/`, the directory `EmbeddedStore.open(name:)` names.
let package = Package(
  name: "ConvexMobile",
  platforms: [.iOS(.v15)],
  products: [.library(name: "ConvexMobile", targets: ["ConvexMobile"])],
  targets: [
    .binaryTarget(name: "ConvexEmbeddedMobile", path: "ConvexEmbedded.xcframework"),
    .target(name: "ConvexMobile", dependencies: ["ConvexEmbeddedMobile"]),
  ]
)
