---
title: Expo and Metro
description: Configure Metro and use the native Embedded store on iOS and Android.
---

# Expo and Metro

Expo development and release builds use
`@estifanos-sh/convex-embedded/expo`. Expo Go cannot load the native module.

Metro currently needs a JavaScript entry that loads the TypeScript config:

```js
require("tsx/cjs");
module.exports = require("./metro.config.ts").default;
```

```ts
import { withConvexEmbedded } from "@estifanos-sh/convex-embedded/metro";
import { getDefaultConfig } from "expo/metro-config";

import schema from "./convex/schema";

export default withConvexEmbedded(getDefaultConfig(__dirname), {
  local: "local",
  schema,
});
```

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
