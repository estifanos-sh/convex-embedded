# Handlers

How the core runs an application's functions in its own JavaScript engine.

## Engine

A device runs its functions in QuickJS-ng over the shim, which defines Convex's runtime globals, each
answering as Convex's V8 does.

## Gate

The compatibility gate (`node tools/build.ts runtime --gate`) runs every function of the gate
application on the device and on Convex and compares their answers row by row.

## Owned

The core opens one warm engine from the device pack the host installs (`CoreInput::Install`, naming
the manifest whose schema and module graph hashes its pushes name), and every registered function
runs there.

## Exchange

A call is one input and its answer one effect; nothing about a run crosses to the host between.

## Port

A query or mutation runs to its end within its exchange, its reads, writes, nested calls and
`ctx.meta` answered in process from the store, each `await` drained before it answers.

## Pinned

A query reads the version it pinned at its start.

## Staged

A mutation holds the store's gate throughout and stages its writes, committed with its receipt,
schedules and push in one transaction.

## Seeded

A nested call draws from a generator its caller's next draw seeds, so a replay draws what the device
drew.

## Action

An action runs until it awaits an effect: the core answers `runQuery`, `runMutation`, `runAction`,
`ctx.scheduler` and `ctx.storage`; `fetch` goes to the host (`Fetch`, answered by `Fetched`), and
`setTimeout` is the core's schedule wake, never a host timer. No gate is held between effects.

## Budget

A replicated run past Convex's execution limit (the engine's interrupt budget) or transaction limits
(the core's meter) answers `EMBEDDED_INADMISSIBLE` `limitExceeded`, writing nothing; a local run, an
action's included, is held to neither.

## Watched

A watch's query runs here; the core matches what it read (tables, rows, index points and windows,
disclosed fields) against each commit and reruns only the watches a commit reaches.

## Answered

The core decides a watch's answer (queries/watches.yaml, Online), forms its hosted subscription and
pins, holds their scope with the replication client, and publishes only a moved answer, once for all
subscribers, with edits from what each holds (queries/watches.yaml, Fan, Publish); a host hands it to the subscribers it
names.

## Rev

The component's `rev` functions run as the pack module `_component/embedded/rev`, a nested call by
component reference running in the component's scope, whose tables are the store's under `__e_`.

## Hostless

A host holds no handler, realm, `ctx`, entropy or clock swap, or row walker on a run's path; a host
without a pack (a build without the bundler) opens no runner.
