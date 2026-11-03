---
title: The TypeScript package
description: How packages/embedded/src is laid out, what runs where, and how each directory maps onto the crates.
---

`packages/embedded` is the one npm package, `@estifanos-sh/convex-embedded`. Its TypeScript does
three jobs: it is the client an application calls, the thin host around the core on the browser,
Node, Bun and React Native, and the deployment side (the endpoints, the builders and the Convex
component). The device's behaviour lives in the crates; the TypeScript on a device delivers calls
to the core and performs its effects. The entrypoints are `src/*.ts` (`browser.ts`, `node.ts`,
`bun.ts`, `native.ts`, `server.ts`, `schema.ts`, `values.ts`, `local.ts`, `bundler.ts`, `vite.ts`,
`unplugin.ts`, `metro.ts`, `devtools.ts`, `table.ts`, `test.ts`), each exported under its subpath.

## What runs where

| Directory     | Runs                                                                                                   | Over                                                                       |
| ------------- | ------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------- |
| `client`      | the application's thread (`EmbeddedClient`); the core's thread (`CoreRunner`)                          | `kernel`, through the binding                                              |
| `storage`     | wherever the store is: the browser worker, the Node or Bun worker thread, the React Native JS thread   | `node` (addon or module) or `host` (React Native), `binding` via `call.ts` |
| `worker`      | the browser's dedicated worker and the Node or Bun worker thread                                       | `storage`                                                                  |
| `browser`     | the page (`BrowserClient`, the worker's proxy, the offline shell) and the worker (`Coordinator`, OPFS) | the WebAssembly module, the ICU module                                     |
| `node`, `bun` | the main thread (`ThreadClient`) and the worker thread (`Thread`)                                      | the N-API addon                                                            |
| `native`      | the React Native JS thread                                                                             | the TurboModule over `host`'s C ABI                                        |
| `runtime`     | inside QuickJS on the device: Convex's globals and `ctx`                                               | `runtime`, compiled into the pack's `shim` section                         |
| `bundler`     | build time, in the application's bundler or Metro                                                      | the `pack` binary                                                          |
| `server`      | the deployment: the builders and the `page`, `push` and `pull` endpoints                               | the component                                                              |
| `component`   | the deployment: the Convex component, its tables and the sequencer                                     | `sequence` (the TypeScript port)                                           |
| `sequence`    | the deployment only: the TypeScript port of the merge engine                                           | held to `crates/sequence` by `--race merge`                                |
| `schema`      | build time and the deployment; field disclosure also in the pack                                       |                                                                            |
| `contract`    | declarations `tools/generate.ts` evaluates; the wire check at run time                                 | generates parts of `binding`, `value`, `host`, `storage`                   |
| `lib`         | everywhere: the codec, errors, hashing, ids, cursors, `Signal`, time                                   | mirrors `value`                                                            |
| `local`       | the `local.*` builders, at bundle time; their registrations run in the pack                            |                                                                            |
| `devtools`    | the page only: the devtools panel                                                                      |                                                                            |

## The device side

**`client/`.** `EmbeddedClient` is the client an application holds, with Convex's client
surface (`query`, `mutation`, `action`, `watchQuery`, `setAuth`, `connectionState`) so that
Convex's React bindings take it as their client. Each host subclasses it (`BrowserClient`,
`ThreadClient`, `ProcessClient`). `CoreRunner` (`core-runner.ts`) is the runner over the core: it
installs the pack, turns each call into one `CallRequest`, and delivers each watch's published
answers (`watch.ts`, with the edits applied by `patch.ts`). Optimistic updates (`queries.ts`) run
only for mutations the deployment runs, as Convex's do.

**`storage/`.** The JavaScript side of the core's call table and turn loop, shared by every host.
`call.ts` is generated from the binding declaration. `NativeStore` implements the receiver tree
(`binding.ts`). `Loop` (`loop.ts`) runs one `exchange` per turn, woken by a posted message, plus
one timer at the core's next deadline; `Performer` decodes each turn's effects and performs them.
`Artifact` loads the addon or module and checks both contract identities first.

**`worker/`.** What the browser's worker and the Node worker thread share: `Leader`, which hands
the core each runner's attach and the requests it carries, subscribes its watches and relays its
calls (the core numbers providers, judges each carried request and keeps the receipts, in
`crates/kernel/src/scope.rs`); `WorkerRemote`, the socket and transfers; and `PortRunner`, the page's side of the port.

**`browser/`.** The page spawns a dedicated worker per tab (`proxy.ts`) and the page holding the
store's Web Lock compiles the WebAssembly program. `coordinator/` elects one leader per origin over
`BroadcastChannel`s, fenced by terms: the leader's worker opens the store (`runtime.ts` boots the
module over OPFS's sync access handles, places the pack, and opens the core); every other tab's
worker is a follower whose requests it forwards, so one core watch per query serves every tab.
When the leader's tab closes, its locks free, the next page in line promotes, and followers carry
their watches and unsettled requests to the new term, whose core decides each request's fate
(`docs/spec/runtime/tabs.yaml`, Judge). The workers are pipes: which term stands, and what becomes
of a request carried across one, is decided in the leader's core, not here. `shell.ts` is the offline
shell's service worker.

**`node/`, `bun/`.** `ThreadClient` on the main thread starts a worker thread, whose `Thread`
opens the addon's store and runs one `Leader` with a single runner. There is no coordinator.

**`native/`.** `MobileRuntime` checks the bridge, wire and storage identities, then `StoreHandle`
calls the TurboModule (`call` and `give`, with effects returned through a JSI callback). Sockets
and transfers are performed natively; rows are decoded natively into JSI values.

**`runtime/`.** The JavaScript inside the device's engine: `Engine` takes the port and natives off
the global object once, `Registry` evaluates modules lazily, `Context` builds a fresh `ctx` per
run (`Database`, `Query`, `Scheduler`, `Storage`), and `Globals` installs the web globals in the
order of Convex's own runtime. The bundler compiles it into the pack's `shim` section.

## The deployment side

**`server/`.** `defineEmbedded` returns the builders (`replicated.query`, `replicated.mutation`,
`replicated.internalMutation`), the revision helpers, and what the application exports from
`convex/embedded.ts`: the three endpoints, `pull` (a query), `push` and `page` (mutations), and
the internal `version`, `retire` and `hits` that keep a searched text's versions
(`server/versions.ts`). A replicated function registers twice:
as a plain Convex function, whose `ctx.db` captures reads and renders collaborative fields, and as
an internal transport the device's records replay through. The generated
`_embedded/transport/<module>.ts` in the application exports each transport (`Transport.of`), and
`_embedded/<module>.ts` builds the module's `replicated` and `revisions` through
`server/module.ts`, without the endpoints.

**`component/`.** The Convex component `embedded`: the sequencer (`sequencer.ts` and
`sequenced/`: records, the base `B`, merge and Head, placement, the log, retention), the rows of
watched pages and their render of collaborative fields (`rows.ts`, `pages.ts`), the push protocol's joins
(`protocol.ts`), uploads and revisions. `component/local.ts` (the revision helpers' device side) and
`server/device/` are the parts a device bundles.

**`sequence/`.** The TypeScript port of `crates/sequence`, imported only by the component and the
server. No device path imports it.

## Build time

**`bundler/`.** Discovers the application's modules, refuses what a device cannot run
(WebAssembly, `"use node"`), evaluates them with Convex's esbuild, writes the generated
application files, builds the device bundles and runs the `pack` binary to compile them to
bytecode. `vite.ts`, `unplugin.ts` and `metro.ts` adapt it to each bundler.

**`schema/`.** `defineEmbeddedSchema`, `replicatedTable` and `localTable` (`schema/table.ts`, which
the `/table` entry exports alone), the value builders, and field disclosure.

**`contract/`.** The declarations `tools/generate.ts` derives code and identities from; see
[contracts and generated code](/architecture/contracts).

## From a directory to a crate

| TypeScript                            | Crate                                  | Relationship                                        |
| ------------------------------------- | -------------------------------------- | --------------------------------------------------- |
| `storage/call.ts`                     | `binding`                              | generated twins of one declaration                  |
| `storage/loop.ts`, `performer.ts`     | `kernel` through `node`                | the turn loop and performer around `Core::exchange` |
| `browser/`                            | `node` (wasm32), `storage/src/opfs.rs` | the module's host and its files                     |
| `native/`, `cpp/`, `ios/`, `android/` | `host`                                 | the TurboModule and platform IO over the C ABI      |
| `runtime/`                            | `runtime`                              | the two halves of the engine                        |
| `bundler/packer.ts`                   | `runtime` (`pack` binary), `pack`      | compiling and naming the pack                       |
| `sequence/`                           | `sequence`                             | two ports of one engine                             |
| `lib/` codec and hashing              | `value`                                | the same encoding and domains, from one declaration |
