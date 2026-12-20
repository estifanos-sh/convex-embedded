---
title: React Native and Metro
description: Configure Metro and run the native core on iOS and Android from React Native.
---

React Native apps on iOS and Android use `@estifanos-sh/convex-embedded/native`, with React
Native 0.81 or later, the New Architecture and a development or release build: a build that links native code, so a host that
cannot link it (such as Expo Go) cannot load the module. Native Swift and Kotlin apps use the
[iOS](./ios.md) and [Android](./android.md) clients instead.

The native module is its own package, `@estifanos-sh/convex-embedded-react-native`, which the app
adds beside the main package at the same version: autolinking links only an app's direct
dependencies. The app still imports `@estifanos-sh/convex-embedded/native`.

```sh
npm install @estifanos-sh/convex-embedded @estifanos-sh/convex-embedded-react-native convex
```

The module is a pure C++ TurboModule over the native core
([React Native's guide](https://reactnative.dev/docs/the-new-architecture/pure-cxx-modules)). It
needs no Expo module: autolinking adds it to the app on both platforms, and an Expo app links it
the same way. The core, with the store, replication and the QuickJS runtime the handlers run in,
runs on its own thread; the JavaScript thread posts it one batched call a turn and receives each
answer through React Native's call invoker. The socket and file transfers are the platform's
(URLSession on iOS, OkHttp on Android).

Wrap the Metro config:

```js
const { withConvexEmbedded } = require("@estifanos-sh/convex-embedded/metro");
const { getDefaultConfig } = require("@react-native/metro-config");

module.exports = withConvexEmbedded(getDefaultConfig(__dirname));
```

An Expo app takes `getDefaultConfig` from `expo/metro-config` instead. The adapter finds the
application as the [Vite adapter](./browser.md) does, from Metro's `projectRoot`, and takes
its options (`withConvexEmbedded(config, { convexDir, local, schema, pack })`) and `root`. A
schema with a sealed field needs `pack: { signingKey }`, or Metro fails `EMBEDDED_DEFINITION`.

When Metro loads, the adapter writes the generated files every adapter writes
([Browser and Vite](./browser.md)) and compiles the device pack. The development server
serves the pack to the app, and reopens the bundle when Metro's watcher reports a change to the
schema or a device function's sources, so the app reloads without a restart; `react-native
bundle` and `expo export:embed` put the pack where the app carries its resources
(`--assets-dest` on iOS, the bundle's directory on Android), and refuse a command that names no
`--bundle-output`, no `--platform` or, on iOS, no `--assets-dest`. Rebuild the native app after changing the package version.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";

const client = new ConvexEmbeddedClient(process.env.EXPO_PUBLIC_CONVEX_URL, { path: "app.store" });
await client.open();
```

The client takes `path` (default `embedded.store`), the store's file, resolved under
`ConvexEmbedded/` in Application Support on iOS and under `convex-embedded/` in the app's files
directory on Android, with the pack placed beside it as `<path>.pack`; open one client per path. An
empty path is refused `EMBEDDED_INVALID_ARGUMENT`. `keychainAccessGroup` (default none, the app's
own items) is the Keychain access group the store's key and the device's key are kept in on iOS, as
Swift's `keychainAccessGroup`: an app extension sharing the store's App Group container passes the
group the app does, or it reads no key and cannot open the store. A group the app's entitlements
do not grant refuses the open with `EMBEDDED_INVALID_ARGUMENT`; Android ignores the option. A second
process's open of the same store waits until the first closes it, or, on iOS, enters the background
or ends the background time it was launched with, where the store is let go until the app is active
again. `otel` is your
`@opentelemetry/api` module, as
on every client ([Client](../guide/client.md#options)). The module needs iOS 18.0 and Android API 31, as the Swift and Kotlin libraries do.

A native app ships its code in the binary and starts offline with no service worker.

A device links to its user's other devices as on every client ([Peers](../features/peers.md)), read
through `client.peers()`. The core's own thread runs its endpoint: on iOS it finds the user's devices through Bonjour, which needs the
`Info.plist` keys [iOS](./ios.md#peers) names (Expo's `ios.infoPlist`); on Android it
links through the relays the deployment's `CONVEX_EMBEDDED_RELAYS` environment variable names,
with no local discovery yet.

## Further reading

- [React Native's pure C++ modules](https://reactnative.dev/docs/the-new-architecture/pure-cxx-modules)
  and [Metro](https://metrobundler.dev/), the module and bundler this page configures.
- [Shipping updates](../guide/updates.md), signing the pack (`pack.signingKey`) and deploying a new
  version.
- [The host crate](../architecture/crates/host.md), the core's thread under the TurboModule.
