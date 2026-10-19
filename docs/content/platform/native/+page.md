---
title: React Native and Metro
description: Configure Metro and use the native Embedded store on iOS and Android.
---

# React Native and Metro

React Native apps on iOS and Android use `@estifanos-sh/convex-embedded/native`, with the New
Architecture and a development or release build: a build that links native code, so a host that
cannot link it (such as Expo Go) cannot load the module.

The package is a pure C++ TurboModule over the native storage library
([React Native's guide](https://reactnative.dev/docs/the-new-architecture/pure-cxx-modules)). It
needs no Expo module: autolinking adds it to the app on both platforms, and an Expo app is a React
Native app that links it the same way. The core and the script engine run on the library's own
thread; the JavaScript thread posts it one batched call a turn and receives each answer through
React Native's call invoker. The socket and file transfers are the platform's (URLSession on iOS,
OkHttp on Android).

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

An Expo app takes `getDefaultConfig` from `expo/metro-config.js` instead.

Importing `./convex/schema.ts` by its extension needs `allowImportingTsExtensions` in the app's
`tsconfig.json`.

The adapter generates the Embedded contract and local module registry when
Metro loads. Restart Metro after changing the schema or device function graph.

Metro emits no app-shell service worker: a native app ships its code in the binary and starts offline without one.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";

const client = new ConvexEmbeddedClient({
  path: "app.store",
  url: process.env.CONVEX_URL,
});
await client.open();
```

Rebuild the native application after changing the package version or native
configuration. The native build uses the Rust storage library; it does not use the
browser worker or WASM artifact.
