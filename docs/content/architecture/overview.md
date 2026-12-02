---
title: Architecture overview
description: How Convex Embedded runs an application's Convex functions on a device and replicates them with a deployment, from one call to its settlement.
---

Convex Embedded runs an application's ordinary Convex queries and mutations on a device, against
a durable store on that device, and replicates what they write with the application's Convex
deployment. This page describes the system as a whole: what runs where, which crate or directory
owns each part, and the path of one mutation and one query through it. The pages under
Architecture describe each part in more depth. For how an application uses the package, see the
[quickstart](/start/quickstart), the platform pages ([browser](/platform/browser),
[React Native](/platform/native), [iOS](/platform/ios), [Android](/platform/android),
[Node and Bun](/platform/node)) and the [guarantees](/features/guarantees).

## The parts

<svg viewBox="0 0 760 470" role="img" aria-label="The device: application code, a thin host, and the core (handlers in QuickJS, watches, the replication driver and the store) on one thread; the deployment: the application's functions, the embedded endpoints and the component. The host carries the Convex sync socket between them." style="width:100%;height:auto;font-family:inherit;font-size:12px" xmlns="http://www.w3.org/2000/svg">
<defs><marker id="arch-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" fill="currentColor"/></marker></defs>
<g fill="none" stroke="currentColor" stroke-width="1">
<rect x="8" y="8" width="484" height="454" rx="8" stroke-dasharray="4 3" opacity="0.6"/>
<rect x="528" y="8" width="224" height="454" rx="8" stroke-dasharray="4 3" opacity="0.6"/>
<rect x="28" y="38" width="444" height="46" rx="6"/>
<rect x="28" y="120" width="444" height="58" rx="6"/>
<rect x="28" y="214" width="444" height="236" rx="6" stroke-width="1.6"/>
<rect x="44" y="244" width="190" height="74" rx="4"/>
<rect x="266" y="244" width="190" height="74" rx="4"/>
<rect x="44" y="350" width="190" height="88" rx="4"/>
<rect x="266" y="350" width="190" height="88" rx="4"/>
<rect x="548" y="120" width="184" height="96" rx="6"/>
<rect x="548" y="268" width="184" height="168" rx="6"/>
</g>
<g fill="currentColor">
<text x="20" y="26" font-weight="600">Device</text>
<text x="540" y="26" font-weight="600">Deployment (Convex)</text>
<text x="40" y="58" font-weight="600">Application code</text>
<text x="40" y="75">convex/react hooks over the embedded client · Swift and Kotlin SDKs</text>
<text x="40" y="140" font-weight="600">Host: thin IO around the core</text>
<text x="40" y="157">browser worker (WebAssembly, OPFS) · Node/Bun addon · React Native</text>
<text x="40" y="171">TurboModule · Swift/Kotlin over crates/host and its ABIs</text>
<text x="40" y="234" font-weight="600">Core: crates/kernel, one thread</text>
<text x="54" y="262" font-weight="600">Handlers</text>
<text x="54" y="279">crates/runtime: QuickJS-ng</text>
<text x="54" y="294">over the device pack</text>
<text x="54" y="309">(crates/pack, crates/icu)</text>
<text x="276" y="262" font-weight="600">Watches and outbox</text>
<text x="276" y="279">one watch per query, shared;</text>
<text x="276" y="294">answers, publications and</text>
<text x="276" y="309">settlements leave in order</text>
<text x="54" y="368" font-weight="600">Store</text>
<text x="54" y="385">crates/storage: keyspaces,</text>
<text x="54" y="400">views, query, fields, outbox</text>
<text x="54" y="415">over crates/lsm</text>
<text x="54" y="430">(OPFS or files), sealed</text>
<text x="276" y="368" font-weight="600">Replication driver</text>
<text x="276" y="385">crates/remote: push, rows,</text>
<text x="276" y="400">feeds, chunks, uploads,</text>
<text x="276" y="415">hosted calls; merges via</text>
<text x="276" y="430">crates/sequence</text>
<text x="560" y="140" font-weight="600">Application functions</text>
<text x="560" y="157">queries, mutations, actions</text>
<text x="560" y="172">embedded:push · embedded:pull</text>
<text x="560" y="187">(src/server builders)</text>
<text x="560" y="288" font-weight="600">Component</text>
<text x="560" y="305">src/component</text>
<text x="560" y="322">fields: logs, chunks,</text>
<text x="560" y="337">merge, Head, collection</text>
<text x="560" y="354">admissions, receipts,</text>
<text x="560" y="369">revisions, uploads</text>
<text x="560" y="386">keyrings, the peer</text>
<text x="560" y="401">directory</text>
</g>
<g stroke="currentColor" stroke-width="1.2" fill="none">
<line x1="250" y1="86" x2="250" y2="118" marker-start="url(#arch-arrow)" marker-end="url(#arch-arrow)"/>
<line x1="250" y1="180" x2="250" y2="212" marker-start="url(#arch-arrow)" marker-end="url(#arch-arrow)"/>
<line x1="474" y1="149" x2="546" y2="149" marker-start="url(#arch-arrow)" marker-end="url(#arch-arrow)"/>
<line x1="640" y1="218" x2="640" y2="266" marker-start="url(#arch-arrow)" marker-end="url(#arch-arrow)"/>
<line x1="139" y1="320" x2="139" y2="348" marker-start="url(#arch-arrow)" marker-end="url(#arch-arrow)"/>
<line x1="361" y1="320" x2="361" y2="348" marker-start="url(#arch-arrow)" marker-end="url(#arch-arrow)"/>
<line x1="236" y1="394" x2="264" y2="394" marker-start="url(#arch-arrow)" marker-end="url(#arch-arrow)"/>
</g>
<g fill="currentColor" font-size="11">
<text x="258" y="106">calls, watches / answers, publications</text>
<text x="258" y="200">inputs / effects (crates/binding)</text>
<text x="478" y="140">sync socket</text>
<text x="648" y="246">ctx.runMutation</text>
</g>
</svg>

**The application's functions.** Functions built with `replicated.query`,
`replicated.mutation` and their internal forms (`packages/embedded/src/server`) run in two
places: on the deployment as ordinary Convex functions, and on the device; `local.*` functions run
only on the device, and a plain Convex function runs only on the deployment. The bundler
(`packages/embedded/src/bundler`) compiles every function the device runs into the device pack
([pack](/architecture/crates/pack)).

**The core.** `crates/kernel`'s `Core` owns the store, the replication driver, the application's
handlers and every watch, on the one thread its host gives it. The host gives it calls and the
inputs of a turn and performs the effects the turn releases; the core never reads a clock, opens a
socket or waits ([kernel](/architecture/crates/kernel)).

**Handlers.** `crates/runtime` is [QuickJS-ng](https://github.com/quickjs-ng/quickjs), kept warm over
the installed pack. A handler's `ctx.db` reaches the core synchronously through a port, and a
replicated run is metered to Convex's transaction limits ([runtime](/architecture/crates/runtime)).

**The store.** `crates/storage` keeps every kind of durable state as typed keyspaces of one
log-structured engine, `crates/lsm`, beside file arenas and the outbox of unsent writes. Every unit
the engine writes is sealed at rest under AES-256-GCM with a key the host keeps in its secret
slot, and the outbox is the engine's log: each commit is one frame holding the calls it
committed and the engine's batch (`docs/spec/storage/cipher.md`; `docs/spec/storage/outbox.md`,
Batch; [storage](/architecture/crates/storage), [lsm](/architecture/crates/lsm)).

**The replication driver.** `crates/remote` speaks
[Convex's sync protocol](https://github.com/convex/convex-js/blob/main/src/browser/sync/client.ts)
over the store as a state machine that owns no socket and keeps no timer. It pushes queued
mutations through `embedded:push`, watches the deployment's copy of each page of a replicated query
through `embedded:pull`, follows each collaborative field's feed or chunks, transfers files, and
carries the application's own deployment functions on the same socket
([remote](/architecture/crates/remote)). `crates/sequence` is the merge engine for collaborative
fields, with a TypeScript port in `packages/embedded/src/sequence` for the deployment
([sequence](/architecture/crates/sequence)).

**The deployment.** The application exports `push` and `pull` from `defineEmbedded`
(`packages/embedded/src/server`) in `convex/embedded.ts`. `push` replays a device's mutations,
each through its generated transport in a nested `ctx.runMutation`, the application's own handler
under its own name; `pull` answers the device's reads, each page of a query run through the same
transport. A page holds no state on the deployment: its watch is one standing Convex query of its
span that names no device, so every device holding the same rows of a span shares one subscription
(`docs/spec/sync/pages.yaml`, Watch, Stateless). The Convex component in
`packages/embedded/src/component` holds the protocol's state: each collaborative field's log or
chunks, the replicas' admissions and receipts, revisions, uploads, the deployment's secret and
contract, the keyrings of sealed fields, and the directory of devices that share a session
([the TypeScript package](/architecture/packages)).

**Sealed fields.** A field declared `e.sealed` is readable only by the devices of its audience's
members. The device seals it at the call, before the handler runs, and opens it as an answer is
delivered; the record, the outbox, the deployment and every peer hold only the envelope, which a
handler on either side sees as opaque bytes. Who holds the keys is a signed log per audience, a
keyring, written only by members' devices and stored by the component without being read
(`crates/seal`, `packages/embedded/src/keyrings`; `docs/spec/fields/sealed.yaml`;
`docs/spec/sync/keys.yaml`; [sealed fields](/features/sealed-fields)).

**Peers.** A client that opens a `Session` (`@estifanos-sh/convex-embedded/peer`) shares its
writes with its principal's other signed-in devices before the deployment answers. Each write
travels as its effect (the rows it wrote, signed by its author's device key), never as a call to run
again; the deployment's directory names the members, and each device finds and dials them itself
over `crates/endpoint`, an iroh-compatible QUIC endpoint with no I/O of its own, on the local
network or through a relay. A peer's write changes nothing the deployment decides: every record
still reaches the deployment and is judged there (`docs/spec/sync/peers.yaml`, Effects, Members,
Return; [endpoint](/architecture/crates/endpoint), [Peers](/features/peers)).

**The hosts.** A host is the thin layer that performs the core's effects and turns platform
events into inputs. All behaviour is in the core; a host opens sockets, performs HTTP transfers,
reads files, keeps the store's and the device's keys in the platform's secret store, asks the
application for an auth token, and delivers answers to the application's code.

| Host             | Where the core runs                                                                                                                                                                      | Built from                                                     |
| ---------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------- |
| Browser          | a dedicated worker, the WebAssembly module over OPFS, started by the tab that holds the store's lock; every other tab of the origin follows it, and its core judges every tab's requests | `crates/node` (wasm32), `src/browser`, `src/worker`            |
| Node and Bun     | a worker thread, the N-API addon over files                                                                                                                                              | `crates/node`, `src/node`, `src/bun`, `src/worker`             |
| React Native     | the host library's thread, under a C++ TurboModule                                                                                                                                       | `crates/host`, `src/native`, `packages/platforms/react-native` |
| Swift and Kotlin | the host library's thread, under the Convex SDK's API                                                                                                                                    | `crates/host`, `packages/swift`, `packages/kotlin`             |

In the browser, Node and Bun, the JavaScript loop (`packages/embedded/src/storage/loop.ts`) calls
the core synchronously on the thread that opened it, and its performer answers the effects. On
iOS and Android, `crates/host` owns a serial Rust thread per store with one inbox; the platform
posts events to it and performs the effects it hands back. Either way the core sees the same
inputs and releases the same effects, encoded by the call table that `crates/binding` and
`packages/embedded/src/storage/call.ts` are both generated from.

## One mutation, end to end

A replicated mutation `notes.add` called on the device:

1. **Call.** The application calls `client.mutation(api.notes.add, args)`. The embedded client
   (`packages/embedded/src/client/client.ts`, which Convex's React bindings take as their client)
   sees that the pack holds the function and hands it to its `CoreRunner`, which encodes the
   arguments and gives the core a `Call` input.
2. **Run.** In the core's next turn the call gate admits it for the current identity, and
   `Handlers` mints a mutation id from the device's entropy, validates the arguments and opens a
   store run, which holds the store's gate from start to finish. A sealed argument is sealed
   before the handler runs. QuickJS runs the handler, seeded from the mutation id; each `ctx.db`
   read and write goes through the port to the store.
3. **Local commit.** The handler returns. One store transaction commits its rows and its record
   (what the deployment will replay: the call, and for each collaborative field the edits from the
   base it read), and the transaction's frame, the call with the engine's batch, is appended to the
   outbox. The call's answer waits until every watch the commit changed has published, so the
   application never sees a mutation settle before the queries it changed.
4. **Push.** The replication driver's push lane takes queued records oldest first, one
   `embedded:push` call on the session at a time, naming the build's wire contract; the core
   releases the `Send` effect and the host writes the frame. With a session open, the same write
   goes to the device's peers as an effect frame.
5. **Replay.** On the deployment, `push` checks the wire contract and the replica's admission, then
   runs each record's mutation through its transport in a nested `ctx.runMutation`, as Convex would
   run it for a client. A collaborative field kept as a log is decided against the base the device
   wrote on (merge, Head or none); one kept as chunks is judged by what the handler wrote over the
   device's edits. A handler that throws is refused, and its write becomes a `rejected` revision on
   the device rather than vanishing. How the deployment's run decides between the device's write
   and its own is [the CAS model](/architecture/cas).
6. **Settlement.** The answer arrives as a frame. The driver settles each record in one store
   transaction: device ids are bound to deployment ids, the record leaves once answered (a merged or
   Head'ed one once its field's feed brings its entry), the outbox gets a `settled` record, and a
   refusal is archived with its code.
7. **Pull.** Convex runs again every page watch the write reached, and each device whose page
   answer changed writes the deployment's copy to its store. Each watch the new rows reach runs
   again, and the host delivers the new answer.

## One query

A replicated query watched by `useQuery(api.notes.list)`:

1. **Watch.** The client gives the core a `Watch` input. The core keeps one watch per provider
   and request, shared by every subscriber that asks the same thing.
2. **Local run.** The core runs the query in QuickJS over the store and records what it read,
   so a later commit reaches exactly the watches it changed.
3. **Answer.** Online, the answer is the deployment's copy: the watch is loading (`undefined`)
   until the driver has opened the query's page through `embedded:pull` and written its rows to
   the store, except that the device's own writes read back at once. Offline, the store is the
   device's whole truth and the local run is the answer. A paginated list appears a whole
   page at a time, as an in-order prefix.
4. **Publication.** The core releases a `Publish` effect carrying the answer and the edits from
   the previous one; the host hands it to every subscriber.
5. **Changes.** A local commit re-runs the watches its reads reach. A remote write reaches the
   device as an answer of the page's standing `rows` read, carrying the rows that changed; the
   driver applies it and the reached watches run again.

## Where the rules live

The rules in `docs/spec` are the internal specification both the device and the deployment hold,
and `docs/engineering` how their code is written and built; each architecture page names the
rules that govern its part. Every identity that must agree between two artifacts (the wire, the
storage binding, the host bridge, the browser coordination, and the runtime's bytecode) is derived
from declarations and compiled surfaces; see [contracts and generated code](/architecture/contracts).
The [TypeScript package](/architecture/packages) page maps each directory of
`packages/embedded/src` onto the crates, and each crate has a page of its own under Crates.

## Why it is built this way

[Design history](/architecture/decisions) tells why the store is its own log-structured engine
rather than the [SQLite](https://sqlite.org/)-based store it replaced, why handlers run in
QuickJS-ng, and why a device runs a pack compiled ahead of time, with the numbers each decision was
made on. [The CAS model](/architecture/cas) explains the one rule every replicated write is decided
by, and the prior art it rests on. [Influences](/architecture/influences) maps the databases,
papers and Convex sources the design draws from to the places they show up.
