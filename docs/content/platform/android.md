---
title: Android (Kotlin)
description: The Convex Android client's API over the device's own store, for native Android apps.
---

The Android library in `packages/kotlin` (package `sh.estifanos.convex.embedded`, minimum SDK 26) is Convex's
Android client with its calls over the device's store, plus `flush()`, `clear()` and `close()`,
`ServerError.code` and `ServerError.refusal` for a failure that carries an error code,
`ClientException.EmbeddedException`, and `EmbeddedStore`, which `MobileConvexClient` takes as its
`store` parameter. Replicated queries and mutations and device-only functions run on the device,
online or offline, and every other function on the deployment. An empty deployment URL makes a
device-only client, whose deployment calls fail `EMBEDDED_OFFLINE`.

The library and the Gradle plugin are in Maven Central, at the version of the npm package
`@estifanos-sh/convex-embedded` (they release together), not in the npm package. The library's AAR holds the
JNI libraries, so an app adds the dependency and builds nothing else:

```kotlin
// settings.gradle.kts
pluginManagement { repositories { google(); mavenCentral(); gradlePluginPortal() } }
dependencyResolutionManagement { repositories { google(); mavenCentral() } }

// app/build.gradle.kts
dependencies { implementation("sh.estifanos.convex.embedded:android:0.0.19") }
```

To work from a checkout of the repository instead, as the notes demo does, build the core once with
`node tools/build.ts mobile android`, which writes the JNI libraries under
`packages/platforms/react-native/native/android`, then include `packages/kotlin` in the app's
`settings.gradle.kts` as a composite build. The build substitutes the library by name:

```kotlin
// settings.gradle.kts
includeBuild("<path to packages/kotlin>") {
    dependencySubstitution { substitute(module("sh.estifanos.convex.embedded:android")).using(project(":")) }
}
```

```kotlin
val client = ConvexClient("https://<deployment>.convex.cloud")

client.subscribe<Page>("documents:list", mapOf("paginationOpts" to opts)).collect { result -> }
client.mutation("meta:updateLikes", mapOf("id" to id, "delta" to 1.0))
```

`ConvexClientWithAuth(deploymentUrl, authProvider)` takes an `AuthProvider` and exposes its
`authState`, as in Convex's client;
the device keeps each user's rows and writes apart, as the [client](../guide/client.md#authentication)
describes.

The application's functions reach the app as a pack the build compiles, through the Gradle plugin
`sh.estifanos.convex.embedded` (`packages/kotlin/plugin`). Apply it to the app module beside the Android
plugin, at the library's version; from a checkout, include its build in the app's
`settings.gradle.kts` instead (`pluginManagement { includeBuild("<path to packages/kotlin>/plugin") }`):

```kotlin
// app/build.gradle.kts
plugins {
    id("com.android.application")
    id("sh.estifanos.convex.embedded") version "0.0.19"
}
```

The plugin's root is the nearest directory from the project's upward whose `node_modules` holds
`@estifanos-sh/convex-embedded`; from there the package finds the application as the Vite and Metro
adapters do: `convex.json`'s `functions` (default `convex/`), its `schema.ts`, and `local/` beside
it when it exists. `convexEmbedded { root.set(...); convex.set(...); local.set(...) }` overrides
any of them, `name` sets the pack's name (default `convex-embedded`), and `signingKeyFile` is the developer's Ed25519
private key, a PKCS #8 PEM file (`signingKeyFile.set(file("signing.pem"))`; write CI's secret to one): Gradle
reruns the pack when it changes, and the pack's manifest is signed with it and its public half is bundled as `<name>.key`, the key the
device verifies every pack it installs under; a build without one installs unverified, and a
schema with a [sealed field](../features/sealed-fields.md) fails the build `EMBEDDED_DEFINITION` without one. The tasks run the first `node`
they find, which must be 22.12 or later (its version is not checked), with the package's `dist/internal/platform.mjs`: each build bundles the device functions
and compiles them with the packer the package carries, into the app's assets, one
`packConvexEmbedded<Variant>` task for each variant. A task reruns when any file the functions
import, the application's `package.json`, its lockfile or the installed package changes. Android
Studio launched from the Dock hands Gradle no shell `PATH`, so `node` is the file
`CONVEX_EMBEDDED_NODE` names, else the first on `PATH`, in `/opt/homebrew/bin`, `/usr/local/bin`,
Volta's, fnm's default or the newest nvm version's directory.

An application with no web or Swift client writes the files `npx convex dev` deploys with
`./gradlew generateConvexEmbedded`: `_embedded/`
beside the Convex functions, as the Vite and Metro adapters write them on every build. Run it
after changing the functions, then push them.

`EmbeddedStore.open(context, path, name)` names the store's path (default `embedded.store`, under
the app's files' `convex-embedded` directory unless absolute) and the pack (default
`convex-embedded`), which the plugin stores uncompressed and the client maps where it lies in
the app's package, nothing copied. A `ConvexClient` opens the default store of the application's context; another store
goes through its client factory:
`ConvexClient(url) { url, id, sub -> MobileConvexClient(url, id, sub, EmbeddedStore.open(context, "other.store")) }`.

Beside Convex's API the client has `flush()`, which returns once every write the client made is
durable on the device, `clear()`, which drops the signed-in user's stored rows before a sign-out
and keeps the writes not yet sent, which sync, `close()`, which closes the store once every write is durable and ends replication, after which
subscriptions emit nothing more, and
`connectionStateFlow`, a `StateFlow` of Convex's `ConnectionState` (convex-js's
`connectionState()` and `subscribeToConnectionState()`): every write the device committed and the
deployment has not settled counts in `inflightMutations`, offline too, so the client is synced
only while `isWebSocketConnected` holds and nothing is in flight. `timeOfOldestInflightRequest` is
an `Instant?`, the wall time the oldest of them was requested at. `protocolFlow`, a `StateFlow` of
`ProtocolState`, is `CURRENT`, or while the deployment is of another wire contract the side that
takes new code, `UPDATE` (this app), `DEPLOY` (the deployment) or `REBUILD` (two builds of one
release), so the app can ask its user to [update](../guide/updates.md#asking-users-to-update).
`failureFlow`, a `StateFlow` of `ClientException.EmbeddedException?`, holds the failure
replication stopped by (`code` `INVARIANT` for a fault of the sync driver's own, `REPLICATION` for
an answer of the deployment's the device cannot take) until the network comes back up or the
client starts again, never on a timer, and null otherwise; queries keep answering from the store
meanwhile ([connection state](../guide/client.md#connection-state)). `pausedFlow`, a `StateFlow` of
`Paused?`, is `Token` while sync waits on a sign-in token, `Identity` while the deployment has yet to
accept it, and null otherwise, so the app can say it waits to sign in. `peersFlow`, a `Flow` of
`List<PeerRoom>` (convex-js's `peers()` and `subscribeToPeers()`), emits the rooms this device is
seated in and how far each member's edits have reached it while it is collected
([peers](../features/peers.md)). `transitionFlow`, a `Flow` of `Unit` (the `onTransition` of convex-js's
`BaseConvexClient`), emits on the main thread once for each change the client's subscriptions are
handed, after every subscription's collector resumed with its result: a collector of it reads
every subscription at the same change, so state derived from several queries is derived there,
while one subscription's collector may run before another's result of the same change arrives.
Collect it on the dispatcher the subscriptions are collected on. A failure with one of the
[error codes](../reference/errors.md) is a `ServerError` carrying `code` and `refusal`.

The core runs on its own thread; the socket and file transfers are OkHttp's.

The device's own key functions of [sealed fields](../features/sealed-fields.md#your-devices-keys) are
called by name, as any function: `client.subscribe<KeyState>("_embedded/keys:state")` with a
serializable class of the state's fields, and `client.mutation("_embedded/keys:unlock",
mapOf("value" to code))`. The device's key is a file beside the store, sealed under a key the
Android Keystore holds; a backup restored to another device reads it as empty.

## Sessions

`Session.open(client)` opens a [session](../features/peers.md) of the client's store, which shares each write with the
signed-in user's other devices as it lands, before the deployment answers; `stateFlow` is a
`StateFlow` of where it stands, `SessionState.Open(links, refused)` with the links whose handshake
completed and the `PeerRefusal` of the latest refused link, or `SessionState.Closed` after
`close()`. A session advertises on the local network through `NsdManager` and finds the user's
devices there from API 34 (below it the device is found by them, and dials them through a relay),
and reaches the rest through the relays the deployment's `CONVEX_EMBEDDED_RELAYS` environment
variable names (`npx convex env set CONVEX_EMBEDDED_RELAYS https://relay.example`, several
comma-separated). The library's manifest asks for nothing more than `INTERNET` and
`ACCESS_NETWORK_STATE`.

The notes demo's Android app, `demos/notes/android`, is a Jetpack Compose app built this way:
`gradle assembleDebug -PdeploymentUrl=<url>` (else the repository's `.env.local`'s
`VITE_CONVEX_URL`), and `-PsigningKeyFile=<pem>` to sign its pack.

## Further reading

- [Client](../guide/client.md#authentication), how a device keeps each user's rows and writes apart.
- [Shipping updates](../guide/updates.md), signing the pack and deploying a new version.
- [Convex's Android client](https://github.com/get-convex/convex-mobile), the API this library keeps.
- [The host crate](../architecture/crates/host.md), the core's thread and its JNI entry points.
