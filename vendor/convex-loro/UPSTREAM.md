# convex-loro provenance

`convex-loro` contains selected oplog and binary-codec source from
`loro-internal` 1.13.1 in
[`loro-dev/loro`](https://github.com/loro-dev/loro) at commit
`34cbaba63c37c6758ce183888424bdc890a25367`.

It is vendored under Loro's MIT license. Document state, handlers, events,
subscriptions, undo, awareness, JSONPath, and upstream tests are deliberately
excluded. The crate exposes only the oplog codec needed by the Convex
WebAssembly compactor.

`upstream/loro-internal` is the pinned 1.13.1 state closure used only by the
isolated scalar and structural materializers. Its authored manifest excludes
upstream development tooling, examples, benchmarks, integration tests, JSONPath,
and JavaScript bindings. It remains under the same MIT license. The compact and
oplog verifier paths do not depend on `loro-internal` at all.
