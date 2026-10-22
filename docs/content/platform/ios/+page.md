---
title: iOS (Swift)
description: The Convex Swift client's API over the device's own store, for native iOS apps.
---

# iOS (Swift)

`ConvexMobile`, the Swift package in `packages/swift` (iOS 15 or later), is Convex's Swift client
(`convex-swift`) with its calls over the device's store, plus `flush()` and `close()`, the `store`
parameter of the initializer, `EmbeddedStore`, and `ClientError.EmbeddedError` for a failure that
carries an error code: code written against `convex-swift` compiles against it unchanged. Replicated queries and mutations run on the device,
online or offline, and every other function on the deployment. The package links the core as
`ConvexEmbedded.xcframework`.

Neither the Swift package nor the pack compiler script is in the npm package: work from a checkout
of the repository. Build the core once with `node tools/build.ts mobile ios`, which writes
`ConvexEmbedded.xcframework` under `packages/embedded/native/apple`, then add `packages/swift` to the
app as a local Swift package (Xcode's Add Package Dependencies, Add Local, or a
`.package(path:)` entry) and link its `ConvexMobile` product.

```swift
import ConvexMobile

let client = ConvexClient(deploymentUrl: "https://<deployment>.convex.cloud")

let documents = client.subscribe(to: "documents:list", with: ["paginationOpts": opts], yielding: Page.self)
try await client.mutation("meta:updateLikes", with: ["id": id, "delta": 1.0])
```

`ConvexClientWithAuth` takes an `AuthProvider` and publishes its `AuthState`, as in `convex-swift`;
the device keeps each user's rows and writes apart, as the [client](/guide/client#authentication)
describes.

The application's functions reach the app as a pack the build compiles. A Run Script build phase,
placed before Copy Bundle Resources, runs the packer the Kotlin library's Gradle plugin also runs:

```sh
node <path to packages/kotlin>/gradle/pack.ts "$SRCROOT/<app root>" convex \
  "$TARGET_BUILD_DIR/$UNLOCALIZED_RESOURCES_FOLDER_PATH" convex-embedded
```

It writes `convex-embedded.pack/` into the bundle. `EmbeddedStore.open(path:name:)` names the
store's path (default `embedded.store`, under Application Support's `convex-embedded` directory
unless absolute) and the pack (default `convex-embedded`); the client places the pack once, off the calling thread, when it
opens the store. Pass a store as `ConvexClient(deploymentUrl:store:)`.

Beside `convex-swift`'s API the client has:

- `flush()`, which returns once every write this client made is durable on the device, and
  `close()`, which closes the store once every write is durable and ends replication;
- `ClientError.EmbeddedError(msg:code:refusal:)`, a failure with one of the
  [error codes](/reference/errors).

The core runs on its own thread; the socket and file transfers are URLSession's.
