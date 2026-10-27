---
title: React Native and Metro
description: Configure Metro and run the native core on iOS and Android from React Native.
---

# React Native and Metro

React Native apps on iOS and Android use `@estifanos-sh/convex-embedded/native`, with the New
Architecture and a development or release build: a build that links native code, so a host that
cannot link it (such as Expo Go) cannot load the module. Native Swift and Kotlin apps use the
[iOS](/platform/ios) and [Android](/platform/android) clients instead.

The package is a pure C++ TurboModule over the native core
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
application as the [Vite adapter](/platform/browser) does, from Metro's `projectRoot`, and takes
its options and `root`.

When Metro loads, the adapter writes the generated files every adapter writes
([Browser and Vite](/platform/browser)) and compiles the device pack. The development server
serves the pack to the app, and reopens the bundle when Metro's watcher reports a change to the
schema or a device function's sources, so the app reloads without a restart; `react-native
bundle` and `expo export:embed` put the pack where the app carries its resources
(`--assets-dest` on iOS, the bundle's directory on Android), and refuse a command that names no
such place. Rebuild the native app after changing the package version.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";

const client = new ConvexEmbeddedClient(process.env.EXPO_PUBLIC_CONVEX_URL, { path: "app.store" });
await client.open();
```

A native app ships its code in the binary and starts offline with no service worker.
