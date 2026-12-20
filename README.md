# Convex Embedded

`@estifanos-sh/convex-embedded` runs your Convex queries and mutations on the device, against a
durable local store, and replicates them with your Convex deployment. A replicated mutation
commits on the device at once, online or offline, and the deployment runs the same handler when
the device's write reaches it; that run is the truth. Collaborative fields (text, counters, sets,
documents) merge concurrent edits instead of overwriting them.

One Rust core runs the store, replication and a QuickJS runtime for your handlers on every host:
compiled to WASM in a dedicated browser worker over OPFS, and as a native library on a Node or Bun
worker thread, in React Native, and in the Swift and Kotlin clients for iOS and Android.

```sh
npm install @estifanos-sh/convex-embedded convex
```

A React Native app also adds the native module, at the same version:

```sh
npm install @estifanos-sh/convex-embedded-react-native
```

`convex` 1.52 or newer and Node 22.12 or newer are required. The Node and Bun addon and the pack
compiler come in a platform package the install picks for its machine
(`@estifanos-sh/convex-embedded-darwin-arm64`, `@estifanos-sh/convex-embedded-linux-x64-gnu`). The package has no root import: a
client comes from its platform entrypoint (`/browser`, `/node`, `/bun`, `/native`), the build
adapter from `/vite`, `/metro` or `/unplugin`.

```ts
// convex/documents.ts
export const rename = replicated.mutation({
  args: { id: v.id("documents"), title: v.string() },
  handler: async (ctx, { id, title }) => {
    await ctx.db.patch(id, { title });
  },
});

// the app
const client = new ConvexEmbeddedClient(import.meta.env.VITE_CONVEX_URL);
await client.mutation(api.documents.rename, { id, title }); // committed on the device
```

The client is a drop-in for Convex's `ConvexReactClient`: hand it to `ConvexProvider` and Convex's
own hooks read and write through it.

## Documentation

- [Quickstart](docs/content/start/quickstart.md): a Vite app from an empty directory, step
  by step, every sample from the notes demo in [`demos/notes`](demos/notes).
- [Functions](docs/content/guide/functions.md): the schema's placements, the
  `replicated` and `local` builders, what runs where, and where the device differs from Convex.
- [Client](docs/content/guide/client.md): calls, reads, connection state, authentication,
  `flush` and `reset`.
- Platforms: [browser and Vite](docs/content/platform/browser.md),
  [Node and Bun](docs/content/platform/node.md),
  [React Native and Metro](docs/content/platform/native.md),
  [iOS (Swift)](docs/content/platform/ios.md) and
  [Android (Kotlin)](docs/content/platform/android.md).
- Data: [collaborative fields](docs/content/features/collaborative-fields.md),
  [revisions](docs/content/features/revisions.md),
  [files](docs/content/features/files.md), [search](docs/content/features/search.md)
  and the [guarantees](docs/content/features/guarantees.md).
- Reference: [errors](docs/content/reference/errors.md) and
  [exports](docs/content/reference/exports.md).

How it is built is in the [architecture](docs/content/architecture/overview.md); the
normative specification, for contributors, is in [`docs/spec`](docs/spec/index.md), and the code's
own rules in [`docs/engineering`](docs/engineering/shape.yaml).

## License

Apache License 2.0, as in [`LICENSE`](LICENSE), Copyright Estifanos, LLC. [`NOTICE`](NOTICE) names the
files derived from the Convex Swift and Android SDKs. Every package and release carries `LICENSE`,
`NOTICE` and a `THIRD_PARTY_NOTICES` file for what it links (QuickJS-ng, ICU, the Rust crates), which
`node tools/build.ts version` writes.
