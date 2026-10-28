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
<text x="40" y="157">browser worker + WASM + OPFS · Node/Bun addon · React Native</text>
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
<text x="54" y="430">(OPFS or files)</text>
<text x="276" y="368" font-weight="600">Replication driver</text>
<text x="276" y="385">crates/remote: push, rows,</text>
<text x="276" y="400">feeds, uploads, hosted calls;</text>
<text x="276" y="415">merges via crates/sequence</text>
<text x="560" y="140" font-weight="600">Application functions</text>
<text x="560" y="157">queries, mutations, actions</text>
<text x="560" y="172">embedded:push · pull · page</text>
<text x="560" y="187">(src/server builders)</text>
<text x="560" y="288" font-weight="600">Component</text>
<text x="560" y="305">src/component</text>
<text x="560" y="322">sequencer: records, heads,</text>
<text x="560" y="337">merge, retention</text>
<text x="560" y="354">rows: held pages,</text>
<text x="560" y="369">their members</text>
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

**The application's functions.** An application writes Convex functions as it always does. The
ones it builds with `replicated.query` and `replicated.mutation` (`packages/embedded/src/server`)
run in two places: on the deployment as ordinary Convex functions, and on the device. Functions
built with `local.*` run only on the device. The bundler (`packages/embedded/src/bundler`)
compiles every function the device runs to [QuickJS](https://bellard.org/quickjs/) bytecode and writes the device pack: the
application's modules, the runtime's shim, and Convex's [ICU](https://icu.unicode.org/) data, each a section named by its
digest beside a manifest (`crates/pack`).

**The core.** `crates/kernel` is the device runtime. Its `Core` owns the store, the replication
driver, the application's handlers and every watch, and runs on the one thread its host gives it.
The host advances it two ways: `Core::call` answers one call of the generated table at once (a
read, an id lookup, a file chunk), and `Core::exchange` takes a turn: the inputs the host queued
(calls, watches, socket frames, completions, the network's state), at most one bounded unit of
store maintenance, and back out the effects the turn released (open a socket, send a frame,
publish an answer, settle a call) and whether the core owes more work. An idle core names the
one instant its host's single timer should wake it at. The core never reads a clock, opens a
socket or waits: time arrives with every call as a `value::Time`, entropy once at open (an action's
crypto draws the operating system's), and every wait ends on an input.

**Handlers.** `crates/runtime` is [QuickJS-ng](https://github.com/quickjs-ng/quickjs), kept warm over the installed pack. A handler's
`ctx.db` reads and writes reach the core synchronously through a two-phase port
(`runtime::Port`): reads and writes answer within the run, and an action's effects (`fetch`, for
one) park a promise the core completes later. A replicated run is metered to Convex's
transaction limits; a local one is not.

**The store.** `crates/storage` keeps documents, indexes, search postings, collaborative fields,
the ledger of mutations, the replication state, scheduled jobs and file metadata as typed
keyspaces of one log-structured engine, `crates/lsm`. A transaction commits as one frame of the
engine's log. File bytes live in two append-only arenas beside it, and the replicated writes not
yet sent are also kept in a small two-file outbox whose format is frozen for good, so a later
version that cannot read the store can still replay them.

**The replication driver.** `crates/remote` speaks [Convex's sync protocol](https://github.com/convex/convex-js/blob/main/src/browser/sync/client.ts) over the store. It is a
state machine: the core hands it inputs (a command, a frame, a completion) and takes effects
back; it owns no socket and keeps no timer. It pushes queued mutations through `embedded:push`,
opens and re-runs the deployment's copies of replicated queries through `embedded:pull` and holds
them through `embedded:page`, follows each collaborative field's feed, transfers files, and
carries the application's own deployment functions (actions and non-replicated calls) on the same
socket. `crates/sequence` is the merge engine for collaborative fields; its TypeScript port in
`packages/embedded/src/sequence` runs on the deployment, held to the same output by the merge
race.

**The deployment.** The application exports three functions from the embedded builder (`page`,
`push` and `pull`), built in `packages/embedded/src/server`. They replay a device's mutations by
calling the application's own mutation through `ctx.runMutation`, run its queries for the device,
and keep the device's watched pages current. The Convex component in
`packages/embedded/src/component` holds the protocol's state on the deployment: the sequencer
(records, heads, merge, retention) and the pages each
device holds and their members.

**The hosts.** A host is the thin layer that performs the core's effects and turns platform
events into inputs. All behaviour is in the core; a host opens sockets, performs HTTP transfers,
reads files, asks the application for an auth token, and delivers answers to the application's
code.

| Host             | Where the core runs                                                                                                  | Built from                                              |
| ---------------- | -------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------- |
| Browser          | a dedicated worker, the WASM module over OPFS; one leading worker per origin, whose core judges every tab's requests | `crates/node` (wasm32), `src/browser`, `src/worker`     |
| Node and Bun     | a worker thread, the N-API addon over files                                                                          | `crates/node`, `src/node`, `src/bun`, `src/worker`      |
| React Native     | the host library's thread, under a C++ TurboModule                                                                   | `crates/host`, `src/native`, `cpp/`, `ios/`, `android/` |
| Swift and Kotlin | the host library's thread, under the Convex SDK's API                                                                | `crates/host`, `packages/swift`, `packages/kotlin`      |

In the browser and in Node, the JavaScript loop (`packages/embedded/src/storage/loop.ts`) calls
the core synchronously on the thread that opened it, and its performer answers the effects. On
iOS and Android, `crates/host` owns a serial Rust thread per store with one inbox; the platform
posts events to it and performs the effects it hands back. Either way the core sees the same
inputs and releases the same effects, encoded by the call table that `crates/binding` and
`packages/embedded/src/storage/call.ts` are both generated from.

## One mutation, end to end

A replicated mutation `notes.add` called on the device:

1. **Call.** The application calls `client.mutation(api.notes.add, args)`. The embedded client
   (`packages/embedded/src/client/client.ts`, which Convex's React bindings take as their client) sees that the pack holds the function and hands it to
   its `CoreRunner`, which encodes the arguments and gives the core a `Call` input.
2. **Run.** In the core's next turn the call gate admits it for the current identity, and
   `Handlers` mints a mutation id from the device's entropy, validates the arguments and opens a
   store run, which holds the store's gate from start to finish. QuickJS runs the handler, seeded
   from the mutation id; each `ctx.db` read and write goes through the port to the store.
3. **Local commit.** The handler returns. One store transaction commits its rows, its push
   envelope (the record the deployment will replay, stamped with the wire contract) and, ahead of
   the log, the call's frame in the outbox file. The call's answer waits until every watch the
   commit changed has published, so the application never sees a mutation settle before the
   queries it changed.
4. **Push.** The core marks a pull owed. The replication driver's push lane takes queued
   envelopes in order, at most one batch on the wire, and sends it as an `embedded:push`
   mutation over the session; the core releases the `Send` effect and the host writes the frame.
5. **Replay.** On the deployment, `push` checks the wire contract, then runs each record's
   mutation through `ctx.runMutation` on the application's own mutation, as Convex would run it
   for a client. The component's sequencer receives the record, compiles its collaborative-field
   edits against the base the device wrote on (merge, head, or none), and fans the change out to
   every watched page it touched. A handler that throws is refused, and its write becomes a
   `rejected` revision on the device rather than vanishing. How the deployment's run decides
   between the device's write and its own is [the CAS model](/architecture/cas).
6. **Settlement.** The answer arrives as a frame. The driver settles each record in one store
   transaction: device ids are bound to deployment ids, the envelope is deleted, the outbox gets
   a `settled` frame, and a refusal is archived with its code.
7. **Pull.** Convex runs again every page watch the write reached, and each device whose page
   answer changed writes the deployment's copy to its store. Each watch the
   new rows reach runs again, and the host delivers the new answer.

## One query

A replicated query watched by `useQuery(api.notes.list)`:

1. **Watch.** The client gives the core a `Watch` input. The core keeps one watch per provider
   and request, shared by every subscriber that asks the same thing.
2. **Local run.** The core runs the query in QuickJS over the store and records what it read,
   so a later commit reaches exactly the watches it changed.
3. **Answer.** Online, the answer is the deployment's copy: the watch is loading (`undefined`)
   until the driver has opened the query's page through `embedded:pull`, held it through
   `embedded:page`, and written its rows to the store. Offline, the store is the device's whole
   truth and the local run is the answer. A paginated list appears a whole page at a time, as an
   in-order prefix.
4. **Publication.** The core's outbox releases a `Publish` effect carrying the answer and the
   edits from the previous one; the host hands it to every subscriber.
5. **Changes.** A local commit re-runs the watches its reads reach. A remote write reaches the
   device as a changed answer of a page's watch; the driver applies it and the reached watches
   run again.

## Where the rules live

The rules in `docs/spec` are the internal specification both the device and the deployment hold,
and `docs/engineering` how their code is written and built; each architecture page names the
rules that govern its part. Every identity that must agree
between two artifacts (the wire, the storage binding, the host bridge, the browser
coordination, and the runtime's bytecode) is derived from declarations and compiled surfaces; see
[contracts and generated code](/architecture/contracts). The
[TypeScript package](/architecture/packages) page maps each directory of `packages/embedded/src`
onto the crates, and each crate has a page of its own under Crates.

## Why it is built this way

[Design history](/architecture/decisions) tells why the store is its own log-structured engine
rather than the [SQLite](https://sqlite.org/)-based store it replaced, why handlers run in QuickJS-ng, and why a device
runs a pack compiled ahead of time, with the numbers each decision was made on.
[The CAS model](/architecture/cas) explains the one rule every replicated write is decided by,
and the prior art it rests on. [Influences](/architecture/influences) maps the databases, papers and Convex sources the design
draws from to the places they show up.
