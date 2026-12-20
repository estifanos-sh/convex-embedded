---
title: iOS (Swift)
description: The Convex Swift client's API over the device's own store, for native iOS apps.
---

`ConvexEmbedded`, the Swift package (iOS 15.1 or later), is Convex's Swift client
(`convex-swift`, module `ConvexMobile`) with its calls over the device's store, plus `flush()`, `clear()` and `close()`, the `store`
parameter of the initializer, `EmbeddedStore`, and `ClientError.EmbeddedError` for a failure that
carries an error code: code written against `convex-swift` compiles against it unchanged once it imports
`ConvexEmbedded` instead of `ConvexMobile` (the module has its own name, so an app can link both),
except an exhaustive `switch` over `ClientError`, which needs the `EmbeddedError` case. Replicated queries
and mutations and device-only functions run on the device, online or offline, and every other
function on the deployment. An empty `deploymentUrl` makes a device-only client, whose deployment
calls fail `EMBEDDED_OFFLINE`. The package links the core as
`ConvexEmbedded.xcframework`.

Add it in Xcode with File, Add Package Dependencies, the URL
`https://pkg.estifanos.sh/swift/convex-embedded.git`, and the version matching the
`@estifanos-sh/convex-embedded` the app installs (the repository holds one tag per release,
the npm version), then link its `ConvexEmbedded` product to the
app's target. The package names the core, `ConvexEmbedded.xcframework`, by its URL and checksum. That
release tree, from `node tools/build.ts mobile ios --release <version> <dir>`, is the only form of the
package an app can consume: `packages/swift` in a checkout points at a local XCFramework build.

```swift
import ConvexEmbedded

let client = ConvexClient(deploymentUrl: "https://<deployment>.convex.cloud")

let documents = client.subscribe(to: "documents:list", with: ["paginationOpts": opts], yielding: Page.self)
try await client.mutation("meta:updateLikes", with: ["id": id, "delta": 1.0])
```

`ConvexClientWithAuth(deploymentUrl:authProvider:store:)` takes an `AuthProvider` and publishes
its `AuthState`, as in `convex-swift`;
the device keeps each user's rows and writes apart, as the [client](../guide/client.md#authentication)
describes.

The application's functions reach the app as a pack the build compiles, through the package's two
plugins, which take no options but a signing key. Both find the application the same way: its root is the nearest
directory, from the Xcode project's upward, whose `node_modules` holds
`@estifanos-sh/convex-embedded` (`npm install` there first), and from there the package finds the
rest as the Vite and Metro adapters do: `convex.json`'s `functions` (default `convex/`), its
`schema.ts`, and `local/` beside it when it exists. Both run the package's
`dist/internal/platform.mjs` with the first `node` they find, which must be 22.12 or later (its
version is not checked): the file `CONVEX_EMBEDDED_NODE` names, else
the first on the build's `PATH`, in `/opt/homebrew/bin`, `/usr/local/bin`, Volta's, fnm's default
or the newest nvm version's directory. Xcode asks once to trust each. A build reruns the pack when
any file the functions import, the application's `package.json`, its lockfile or the installed
package changes.

- Add `PackConvexEmbedded` under the app target's Build Phases, Run Build Tool Plug-ins. Each
  build bundles the device functions and compiles them with the pack compiler the npm package
  carries.
- After changing the functions, run `GenerateConvexEmbedded` from the project's context menu in
  Xcode's navigator (or `swift package --allow-writing-to-package-directory
  generate-convex-embedded` where a `Package.swift` sits at the root). As the Vite and Metro
  adapters do, it writes `_embedded/`
  beside the functions; commit them and push with `npx convex dev`. A command plugin may write
  the package's directory alone: where the functions lie elsewhere, run `swift package
  --allow-writing-to-directory <functions directory> generate-convex-embedded`, which a refused
  write names.

It writes `<name>.pack/` into the bundle, the name being the environment variable
`CONVEX_EMBEDDED_PACK_NAME` (default `convex-embedded`; Gradle's `name` and the pack's `<name>.key` follow the same rule). Given the path of the developer's Ed25519 private key, a PKCS #8
PEM file, in the environment variable `CONVEX_EMBEDDED_SIGNING_KEY_FILE` (a path, as SwiftPM may write the
environment to disk, a relative one read from the package's or Xcode project's directory; the Vite and Metro adapters' `pack.signingKey` is the PEM; write CI's secret to a file),
`PackConvexEmbedded` signs the pack's manifest and bundles the
public half as `<name>.key` (`convex-embedded.key`), the key the device verifies every pack it installs under; a
build without one installs its pack unverified, and a schema with a
[sealed field](../features/sealed-fields.md) fails the build `EMBEDDED_DEFINITION` without one. `EmbeddedStore.open(path:name:keychainAccessGroup:)` names the
store's path (default `embedded.store`, under Application Support's `convex-embedded` directory
unless absolute) and the pack, which must be the name the build wrote (default `convex-embedded`), which the client maps where it lies in
the app's bundle, nothing copied. `keychainAccessGroup` (default `nil`, the app's own items) is the
Keychain access group the store's key and the device's key are kept in: an app extension sharing the
store passes the group the app does, or it reads no key and cannot open the store. A group the app's
entitlements do not grant refuses the open with `EMBEDDED_INVALID_ARGUMENT`. One process holds a store at a
time: the extension's open waits until the app closes its client or enters the background (or, launched
in the background, ends its background time), where the client lets the store go so iOS never suspends the app holding a file lock, and takes it back as the
app returns to the foreground. Pass a store as `ConvexClient(deploymentUrl:store:)`.

Beside `convex-swift`'s API the client has:

- `flush()`, which returns once every write this client made is durable on the device;
  `clear()`, which drops the signed-in user's stored rows before a sign-out and keeps the writes
  not yet sent, which sync; and `close()`, which closes the store once every write is durable and
  ends replication;
- `ClientError.EmbeddedError(msg:code:refusal:)`, a failure with one of the
  [error codes](../reference/errors.md).
- `watchConnectionState()`, a publisher of Convex's `ConnectionState` (convex-js's
  `connectionState()` and `subscribeToConnectionState()`), the current state first: every write
  the device committed and the deployment has not settled counts in `inflightMutations`, offline
  too, so the client is synced only while `isWebSocketConnected` holds and nothing is in flight.
  `timeOfOldestInflightRequest` is a `Date?`, the wall time the oldest of them was requested at.
- `watchProtocol()`, a publisher of `ProtocolState`, the current value first: `.current`, or while
  the deployment is of another wire contract the side that takes new code, `.update` (this app),
  `.deploy` (the deployment) or `.rebuild` (two builds of one release), so the app can ask its user
  to [update](../guide/updates.md#asking-users-to-update).
- `watchFailure()`, a publisher of `ClientError?`, the current value first: the
  `.EmbeddedError` replication stopped by (`code` `.invariant` for a fault of the sync driver's
  own, `.replication` for an answer of the deployment's the device cannot take), nil once the
  network comes back up or the client starts again, never on a timer. Queries keep answering from
  the store meanwhile ([connection state](../guide/client.md#connection-state)).
- `watchPeers()`, a publisher of `[PeerRoom]` (convex-js's `peers()` and `subscribeToPeers()`): the
  rooms this device is seated in and how far each member's edits have reached it, published while
  a subscriber observes them ([peers](../features/peers.md)).
- `watchTransitions()`, a publisher of `Void` (the `onTransition` of convex-js's
  `BaseConvexClient`): once on the main thread for each change the client's subscriptions are
  handed, after every subscription's sink received its value of it, in the same block. A sink of
  it reads every subscription at the same change, so state derived from several queries is
  derived there: one subscription's sink may run before another's value of the same change
  arrives.

The core runs on its own thread; the socket and file transfers are URLSession's.

The device's own key functions of [sealed fields](../features/sealed-fields.md#your-devices-keys) are
called by name, as any function: `client.subscribe(to: "_embedded/keys:state", yielding:
KeyState.self)` with a `Decodable` of the state's fields, and `client.mutation("_embedded/keys:unlock",
with: ["value": code])`. The device's key is a Keychain item of the app, or of
`keychainAccessGroup`, never synchronized or migrated to another device.

## Sessions

`Session.open(_:)` opens a [session](../features/peers.md) of the client's store, which shares each write with the
signed-in user's other devices as it lands, before the deployment answers; `state()` and
`watchState()` (the current value first) read where it stands, `.open(links:refused:)` with the
links whose handshake completed and the `PeerRefusal` of the latest refused link, or `.closed`
after `close()`. A session finds the user's devices on the local network through Bonjour and
reaches the rest through the relays the deployment's `CONVEX_EMBEDDED_RELAYS` environment variable
names (`npx convex env set CONVEX_EMBEDDED_RELAYS https://relay.example`, several
comma-separated). iOS asks the user before an app uses the local network, so the
app's `Info.plist` names why and the service the session advertises:

```xml
<key>NSLocalNetworkUsageDescription</key>
<string>Syncs your edits straight to your other devices on this network.</string>
<key>NSBonjourServices</key>
<array>
  <string>_convex-embedded._udp</string>
</array>
```

Without them the session links only through a relay.

## Further reading

- [Client](../guide/client.md#authentication), how a device keeps each user's rows and writes apart.
- [Shipping updates](../guide/updates.md), signing the pack and deploying a new version.
- [convex-swift](https://github.com/get-convex/convex-swift), the API this package keeps.
- [The host crate](../architecture/crates/host.md), the core's thread and its C ABI.
