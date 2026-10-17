---
title: Expo and Metro
description: Configure Metro and use the native Embedded store on iOS and Android.
---

# Expo and Metro

Expo development and release builds use
`@estifanos-sh/convex-embedded/expo`. Expo Go cannot load the native module.

Write the Metro config as `metro.config.mts`. Expo and Metro load it as an ES module with
Node's own type stripping, so its relative imports name their files with the extension, and a
package without an `exports` map, such as `expo`, is imported by its file:

```ts
import { withConvexEmbedded } from "@estifanos-sh/convex-embedded/metro";
import { getDefaultConfig } from "expo/metro-config.js";

import schema from "./convex/schema.ts";

export default withConvexEmbedded(getDefaultConfig(import.meta.dirname), {
  local: "local",
  schema,
});
```

Importing `./convex/schema.ts` by its extension needs `allowImportingTsExtensions` in the app's
`tsconfig.json`.

The adapter generates the Embedded contract and local module registry when
Metro loads. Restart Metro after changing the schema or device function graph.

Metro emits no app-shell service worker: a native app ships its code in the binary and starts offline without one.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/expo";

const client = new ConvexEmbeddedClient({
  path: "app.store",
  url: process.env.EXPO_PUBLIC_CONVEX_URL,
});
await client.open();
```

Rebuild the native application after changing the package version or native
configuration. Expo uses the Rust-native storage library; it does not use the
browser worker or WASM artifact.
