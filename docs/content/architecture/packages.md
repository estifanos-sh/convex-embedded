---
title: The TypeScript package
description: How the npm packages are split, how packages/embedded/src is laid out, what runs where, and how each directory maps onto the crates.
---

`packages/embedded` is the main npm package, `@estifanos-sh/convex-embedded`. Its TypeScript does
three jobs: it is the client an application calls, the thin host around the core on the browser,
Node, Bun and React Native, and the deployment side (the endpoints, the builders and the Convex
component). The device's behaviour lives in the crates; the TypeScript on a device delivers calls
to the core and performs its effects.

## The npm packages

The native artifacts ship in three more packages under `packages/platforms/`, each released at the
main package's version:

| Package                                       | Holds                                                                                                                             | Installed                                                       |
| --------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------- |
| `@estifanos-sh/convex-embedded`               | the TypeScript, the browser's WebAssembly module and its capability and ICU modules                                               | by the application                                              |
| `@estifanos-sh/convex-embedded-darwin-arm64`  | the Node and Bun addon (`convex-embedded.node`) and the pack compiler (`pack`)                                                    | as an optional dependency of the main package, on that platform |
| `@estifanos-sh/convex-embedded-linux-x64-gnu` | the pack compiler (`pack`) for Linux on x64 with glibc; a Node client there loads a source-built addon (`CONVEX_EMBEDDED_NATIVE`) | as an optional dependency of the main package, on that platform |
| `@estifanos-sh/convex-embedded-react-native`  | the iOS XCFramework, the Android libraries, the C++ TurboModule, its spec and podspec                                             | by a React Native application, beside the main package          |

A React Native application lists the React Native package itself, since autolinking sees only an
application's direct dependencies, but imports only `@estifanos-sh/convex-embedded/native`. The
Swift and Kotlin libraries are `packages/swift` and `packages/kotlin`, outside npm.

The main package's entrypoints are `src/*.ts` (`browser.ts`, `node.ts`, `bun.ts`, `native.ts`,
`peer.ts`, `server.ts`, `schema.ts`, `values.ts`, `local.ts`, `table.ts`, `bundler.ts`, `vite.ts`,
`unplugin.ts`, `metro.ts`, `devtools.ts`, `test.ts`), each exported under its subpath, beside
`convex.config` (the component) and `bun/native` (the Bun addon's loader). The `internal/*`
subpaths (`replicated`, `transport`, `settle`, `local`, `keyrings`, `device`) are what the
application's generated `convex/_embedded/` modules import; an application never imports them
itself.

## What runs where

| Directory     | Runs                                                                                                                                     | Over                                                                       |
| ------------- | ---------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| `client`      | the application's thread (`EmbeddedClient`); the core's thread (`CoreRunner`)                                                            | `kernel`, through the binding                                              |
| `storage`     | wherever the store is: the browser worker, the Node or Bun worker thread, the React Native JS thread                                     | `node` (addon or module) or `host` (React Native), `binding` via `call.ts` |
| `worker`      | the browser's dedicated worker and the Node or Bun worker thread                                                                         | `storage`                                                                  |
| `browser`     | the page (`BrowserClient`, the worker's proxy, a following tab's coordinator, the offline shell) and the worker (OPFS, the relay socket) | the WebAssembly module, its capability and ICU modules                     |
| `node`, `bun` | the main thread (`ThreadClient`) and the worker thread (`Thread`)                                                                        | the N-API addon                                                            |
| `native`      | the React Native JS thread                                                                                                               | the TurboModule over `host`'s C ABI                                        |
| `peer`        | the application's thread: `Session`, a store's shared session with its principal's other devices                                         | `kernel`, `endpoint`                                                       |
| `runtime`     | inside QuickJS on the device: Convex's globals and `ctx`                                                                                 | `runtime`, compiled into the pack's `shim` section                         |
| `bundler`     | build time, in the application's bundler or Metro                                                                                        | the `pack` compiler                                                        |
| `server`      | the deployment: the builders and the `push` and `pull` endpoints                                                                         | the component                                                              |
| `component`   | the deployment: the Convex component and its tables                                                                                      | `sequence` (the TypeScript port)                                           |
| `keyrings`    | the deployment: the keyring functions of sealed fields, generated into `_embedded/keyrings.ts`                                           | the component                                                              |
| `sequence`    | the deployment only: the TypeScript port of the merge engine                                                                             | held to `crates/sequence` by `--race merge`                                |
| `schema`      | build time and the deployment; field disclosure and sealing also in the pack                                                             |                                                                            |
| `contract`    | declarations `tools/generate.ts` evaluates; the wire check at run time                                                                   | generates parts of `binding`, `value`, `host`, `storage`, `seal`           |
| `lib`         | everywhere: the codec, errors, hashing, ids, cursors, `Signal`, time, the sealed layouts                                                 | mirrors `value` and `seal`                                                 |
| `local`       | the `local.*` builders, at bundle time; their registrations run in the pack                                                              |                                                                            |
| `devtools`    | the page only: the devtools panel                                                                                                        |                                                                            |

## The device side

**`client/`.** `EmbeddedClient` is the client an application holds, with Convex's client
surface (`query`, `mutation`, `action`, `watchQuery`, `setAuth`, `connectionState`) so that
Convex's React bindings take it as their client. Each host subclasses it (`BrowserClient`,
`ThreadClient`, and `ProcessClient` for React Native). `CoreRunner` (`core-runner.ts`) is the
runner over the core: it installs the pack, turns each call into one `CallRequest`, and delivers
each watch's published answers (`watch.ts`, with the edits applied by `patch.ts`). Optimistic
updates (`queries.ts`) run only for mutations the deployment runs, as Convex's do.

**`storage/`.** The JavaScript side of the core's call table and turn loop, shared by every host.
`call.ts` is generated from the binding declaration. `NativeStore` implements the receiver tree
(`binding.ts`). `Loop` (`loop.ts`) runs one `exchange` per turn, woken by a posted message, plus
one timer at the core's next deadline; `Performer` decodes each turn's effects and performs them.
`Artifact` loads the addon or module and checks both contract identities first. `peer.ts` is the
host's side of a session: the endpoint, and what the core last reported of the session's links.

**`worker/`.** What the browser's worker and the Node worker thread share: `Leader`, which hands
the core each runner's attach and the requests it carries, subscribes its watches and relays its
calls (the core numbers providers, judges each carried request and keeps the receipts, in
`crates/kernel/src/scope.rs`); `WorkerRemote`, the socket and transfers; and `PortRunner`, the
page's side of the port.

**`browser/`.** The tabs of one origin share one store. The page that holds the store's Web Lock
starts the one dedicated worker (`proxy.ts`) and compiles the WebAssembly program while the
worker's script loads; the worker opens the store (`runtime.ts` boots the module over OPFS's sync
access handles, places the pack, and opens the core) and leads under a term. Every other tab starts
no worker: its coordinator runs in the page (`inline.ts`), opens no store and forwards its requests
over `BroadcastChannel`s, so one core watch per query serves every tab. When the leading tab
closes, its lock frees, the next page in line starts its worker in the lock's grant, and followers
carry their watches and unsettled requests to the new term, whose core decides each request's fate
(`docs/spec/runtime/tabs.yaml`, Leader, Failover, Judge). The coordinators are pipes: which term
stands, and what becomes of a request carried across one, is decided in the leader's core, not
here. The engine's functions on a capability's path (sealing, peers, merge, search, `Temporal`,
WebCrypto, files, forms) are compiled into modules of their own, each read at the first call into
it (`cold.ts`). The store's key lives in an OPFS slot sealed under a non-extractable WebCrypto key
(`slot.ts`), and a session's relay runs over a WebSocket (`endpoint.ts`), since a browser has no
UDP. `shell.ts` is the offline shell's service worker.

**`node/`, `bun/`.** `ThreadClient` on the main thread starts a worker thread, whose `Thread`
opens the addon's store and runs one `Leader` with a single runner. There is no coordinator. The
addon is resolved from the platform package; `bun/addon.ts` names it statically, so
`bun build --compile` can embed it.

**`native/`.** `MobileRuntime` checks the bridge, wire and storage identities, then `StoreHandle`
calls the TurboModule (`call` and `give`, with effects returned through a JSI callback). Sockets,
transfers and the session's endpoint are performed natively; rows are decoded natively into JSI
values.

**`peer/`.** `Session.open(client)` shares the client's store with its principal's other
signed-in devices; its state is the number of member links and the reason the latest link was
refused (`docs/spec/sync/peers.yaml`, Members, Gated). Discovery, dialing and the links themselves
are the core's and the host's.

**`runtime/`.** The JavaScript inside the device's engine: `Engine` takes the port and natives off
the global object once, `Registry` evaluates modules lazily, `Context` builds a fresh `ctx` per
run (`Database`, `Query`, `Scheduler`, `Storage`), and `Globals` installs the web globals in the
order of Convex's own runtime. The bundler compiles it into the pack's `shim` section.

## The deployment side

**`server/`.** `defineEmbedded` returns the builders (`replicated.query`,
`replicated.internalQuery`, `replicated.mutation`, `replicated.internalMutation`), the revision
helpers, and what the application exports from `convex/embedded.ts`: the two endpoints, `pull` (a
query) and `push` (a mutation). A replicated function registers twice: as a plain Convex function,
whose `ctx.db` captures reads and renders collaborative fields, and as an internal transport that a
device's records replay through and a page's reads run through. The generated
`_embedded/transport/<module>.ts` in the application exports each transport (`Transports`, from
`internal/transport`), `_embedded/transport/_settle.ts` the settle's functions
(`internal/settle`), and `_embedded/<module>.ts` builds the module's `replicated` and `revisions`
through `server/module.ts` (`internal/replicated`), without the endpoints, so an application module
never loads the deployment's run of a batch.

**`component/`.** The Convex component `embedded`. `fields.ts` and `sequenced/` keep each
collaborative field's log: its records, merge and Head, placement and collection; `chunks.ts` and
`chunked/` keep a held field as chunks. Beside them: admissions and receipts (`receipts.ts`,
`replicas.ts`, `steps.ts`), uploads (`protocol.ts`), revisions (`rev.ts`), the deployment's
secret, contract and resets (`contracts.ts`), the cursor-sealing keys a page's run reads
(`rows.ts`), the peer directory (`directory.ts`), and the keyrings of sealed fields
(`keyrings.ts`), which it stores and orders without reading. `component/local.ts` (the revision
helpers' device side) and `server/device/` are the parts a device bundles.

**`keyrings/`.** `Keyrings`, behind the generated `_embedded/keyrings.ts`: a keyring's appends and
reads, each one component call under the caller's principal. The deployment authorizes and orders;
members' devices verify.

**`sequence/`.** The TypeScript port of `crates/sequence`, imported only by the component and the
server. No device path imports it.

## Build time

**`bundler/`.** Discovers the application's modules, refuses what a device cannot run
(WebAssembly, `"use node"`), evaluates them with Convex's esbuild, writes the generated
application files, builds the device bundles and runs the `pack` compiler from the platform
package to compile them to bytecode, signing the manifest when given a key. `vite.ts`,
`unplugin.ts` and `metro.ts` adapt it to each bundler.

**`schema/`.** `defineEmbeddedSchema`, `replicatedTable` and `localTable` (`schema/table.ts`, which
the `/table` entry exports alone), the value builders (`e.*`, `e.sealed` and `e.readers` among
them), and field disclosure.

**`contract/`.** The declarations `tools/generate.ts` derives code and identities from; see
[contracts and generated code](/architecture/contracts).

## From a directory to a crate

| TypeScript                                   | Crate                                  | Relationship                                        |
| -------------------------------------------- | -------------------------------------- | --------------------------------------------------- |
| `storage/call.ts`                            | `binding`                              | generated twins of one declaration                  |
| `storage/loop.ts`, `performer.ts`            | `kernel` through `node`                | the turn loop and performer around `Core::exchange` |
| `browser/`                                   | `node` (wasm32), `storage/src/opfs.rs` | the module's host and its files                     |
| `native/`, `packages/platforms/react-native` | `host`                                 | the TurboModule and platform IO over the C ABI      |
| `storage/peer.ts`, `browser/endpoint.ts`     | `endpoint`                             | the host's side of a session's endpoint             |
| `runtime/`                                   | `runtime`                              | the two halves of the engine                        |
| `bundler/packer.ts`                          | `runtime` (`pack` binary), `pack`      | compiling and naming the pack                       |
| `sequence/`                                  | `sequence`                             | two ports of one engine                             |
| `lib/sealed.ts`                              | `seal`                                 | the sealed layouts, from one declaration            |
| `lib/` codec and hashing                     | `value`                                | the same encoding and domains, from one declaration |
