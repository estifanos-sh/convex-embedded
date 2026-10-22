---
title: Android (Kotlin)
description: The Convex Android client's API over the device's own store, for native Android apps.
---

# Android (Kotlin)

The Android library in `packages/kotlin` (package `dev.convex.android`, minimum SDK 26) is Convex's
Android client with its calls over the device's store, plus `flush()` and `close()`,
`ServerError.code` and `ServerError.refusal` for a failure that carries an error code,
`ClientException.EmbeddedException`, and `EmbeddedStore`, which `MobileConvexClient` takes as its
`store` parameter. Replicated queries and
mutations run on the device, online or offline, and every other function on the deployment.

Neither the library nor the Gradle plugin is in the npm package: work from a checkout of the
repository. Build the core once with `node tools/build.ts mobile android`, which writes the JNI
libraries under `packages/embedded/native/android`, then include `packages/kotlin` in the app's
`settings.gradle.kts` as a composite build or project and depend on it from the app module.

```kotlin
val client = ConvexClient("https://<deployment>.convex.cloud")

client.subscribe<Page>("documents:list", mapOf("paginationOpts" to opts)).collect { result -> }
client.mutation("meta:updateLikes", mapOf("id" to id, "delta" to 1.0))
```

`ConvexClientWithAuth` takes an `AuthProvider` and exposes its `authState`, as in Convex's client;
the device keeps each user's rows and writes apart, as the [client](/guide/client#authentication)
describes.

The application's functions reach the app as a pack the build compiles. Apply the Gradle plugin
from the app module, after the Android plugin:

```kotlin
apply(from = "<path to packages/kotlin>/gradle/convex-embedded.gradle.kts")
convexEmbedded { root.set(rootProject.layout.projectDirectory.dir("..")) }
```

`root` is the directory whose `node_modules` hold `@estifanos-sh/convex-embedded`, `convex`
(default `convex`) the Convex directory under it, `local` the device-only function directories and
`name` the pack's name (default `convex-embedded`). The task runs `node` 24 or later, bundles the
device functions and compiles them with the packer the package carries, into the app's assets.

`EmbeddedStore.open(context, path, name)` names the store's path (default `embedded.store`, under
the app's files' `convex-embedded` directory unless absolute) and the pack (default
`convex-embedded`); the client places the pack once, off the calling thread, when it opens
the store. A `ConvexClient` opens the default store of the application's context; another store
goes through its client factory:
`ConvexClient(url) { url, id, sub -> MobileConvexClient(url, id, sub, EmbeddedStore.open(context, "other.store")) }`.

Beside Convex's API the client has `flush()`, which returns once every write the client made is
durable on the device, and `close()`, which closes the store and stops its subscriptions. A
failure with one of the [error codes](/reference/errors) is a `ServerError` carrying `code` and
`refusal`.

The core runs on its own thread; the socket and file transfers are OkHttp's.
