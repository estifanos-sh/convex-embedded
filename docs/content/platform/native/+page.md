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

Write the Metro config as `metro.config.mts`. Metro loads it as an ES module with Node's own type
stripping, so its relative imports name their files with the extension, and a package without an
`exports` map is imported by its file:

```ts
import { withConvexEmbedded } from "@estifanos-sh/convex-embedded/metro";
import { getDefaultConfig } from "@react-native/metro-config";

import schema from "./convex/schema.ts";

export default withConvexEmbedded(getDefaultConfig(import.meta.dirname), {
  local: "local",
  schema,
});
```

An Expo app takes `getDefaultConfig` from `expo/metro-config` instead. Importing
`./convex/schema.ts` by its extension needs `allowImportingTsExtensions` in the app's
`tsconfig.json`. The adapter takes the Vite adapter's options and `root`.

When Metro loads, the adapter writes the generated files every adapter writes
([Browser and Vite](/platform/browser)) and compiles the device pack. The development server
serves the pack to the app; `react-native bundle` and `expo export:embed` put it where the app
carries its resources (`--assets-dest` on iOS, the bundle's directory on Android), and refuse a
command that names no such place. Restart Metro after changing the schema or the device function
graph, and rebuild the native app after changing the package version.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";

const client = new ConvexEmbeddedClient({
  path: "app.store",
  url: process.env.EXPO_PUBLIC_CONVEX_URL,
});
await client.open();
```

A native app ships its code in the binary and starts offline with no service worker.
