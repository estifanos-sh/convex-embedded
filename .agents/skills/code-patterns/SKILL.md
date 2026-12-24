---
name: code-patterns
description: Convex Embedded's TypeScript conventions shown by canonical examples from this repository, each beside the anti-pattern it replaces -- behaviour as a class and data as a record, `static open` as the one factory, `noun.noun.verb` receivers, one receiver per file, builders as the only higher-order functions, decoders instead of `is*` predicates, getters for derived state, explicit state machines, `Signal<T>`, typed errors from `lib/error.ts`, time through `lib/time.ts`, no casts -- plus the conventions-review checklist. Use whenever you write, edit, refactor or review TypeScript in packages/embedded, tools/ or demos/ (a new class or module, a decoder of untrusted input, a component or server function, a bench program), or review any TypeScript diff, even when the task does not mention conventions.
---

# Code patterns

The normative text is `docs/engineering/shape.yaml` (and `docs/engineering/lexicon.yaml` for names);
this skill shows it in our code. When new code has no obvious shape, open the file named beside the closest example
and copy its shape. What a check holds is marked **enforced**: `vp check` and `vp run shape` fail
on it, and the per-edit hook (`tools/hooks/conventions.ts`) reports it when you save. The rest
is judgment; the checklist at the end is how a reviewer applies it.

## 1. Behaviour is a class; data is a record

A shape that only carries values is an `interface` (or a `type` union), a frozen plain object.
Anything with methods or state is a `class`. No method bags returned from functions, no exported
object of functions.

**Canonical: `Signal`, `packages/embedded/src/lib/signal.ts`.** The one observable primitive:
state in private fields, one-word verbs (`get`, `subscribe`, `write`), a getter for what derives.

```ts
export class Signal<T> {
  private readonly listeners = new Set<Listener<T>>();
  private readonly queued = new Set<Listener<T>>();
  constructor(private value: T, private readonly deferred = false) {}
  get(): T { return this.value; }
  get observed(): boolean { return this.listeners.size > 0; }
  subscribe(listener: Listener<T>): () => void { ... }
  write(next: T): void { ... }
}
```

Every observed value is a `Signal<T>`; a port exposes `Source<T>` (its `subscribe` side). Never a
second event emitter or listener set.

A class of statics alone is a value's decoder or codec only: its public statics are `decode` and
`encode` (`Hex`, `Block`, `Reference` in `packages/embedded/src/lib`), with private helpers and
constants beside them (**enforced**: `no-static-only-class`, `docs/engineering/shape.yaml`,
Records). Any other behaviour is an instance, built once at the composition root and passed in
(`Lines`, `packages/embedded/src/client/lines.ts`, built by the client over its logger), or a
method or getter on the class that owns the data (`new TableNumber(number).length`,
`new Pointer(path).read(root)`, `new Seal(key).cap(...)`).

One class per file (**enforced** for exported classes: `one-class-per-file`): a data record beside
its owner goes in a file of its own too (`client/decoded.ts`).

Instead of:

```ts
export const Rows = { read: (...) => ..., write: (...) => ... }; // enforced: no-namespace-object
export class Pointer { static read(...) {...} static write(...) {...} } // enforced: no-static-only-class
export function createRowsReader(store: Store) { return { read() {...} }; } // enforced: no-factory-function, no-method-bag
let current: Partition | undefined; // enforced once a function writes it: explicit-module-ts
```

## 2. Construction is `new`; the one factory is `static open`

`static open(...)` exists only where construction does I/O, and it returns the instance. There are
no `createX`, `buildX`, `bindX` or `makeX` functions (**enforced**: `no-factory-function`) and no
`static of`, `make`, `init` or `create` (**enforced**: `no-make-of-init-factory`); `create` is reserved for persisted entities
(`rows.create`, `revisions.create`).

**Canonical: `Artifact.open`, `packages/embedded/src/storage/artifact.ts`** (loads the addon, then
`Artifact.decode` checks it speaks this package's contracts); also `Bundle.open`
(`packages/embedded/src/bundler/bundle.ts`), `WasmArtifact.open`
(`packages/embedded/src/browser/artifact.ts`).

## 3. Receivers compose as `noun.noun.verb`

Receivers are one-word nouns; nouns are fields; a call reads `client.trace.subscribe`,
`store.field.read`, `watch.open`. Shared runtime state is built once and handed whole, never as a
bag of callbacks.

**Canonical: `Core`, `packages/embedded/src/client/core.ts`**: the store, schema, registry, ids
and the two serialization points, built once by the runner and handed to each executor. One
composition root, `new ConvexEmbeddedClient(url, options)` (per host: `packages/embedded/src/browser.ts`,
`packages/embedded/src/node/client.ts`), builds the tree; collaborators arrive through
constructors.

Ports are interfaces and adapters are classes that `implements` them: `StorePort`
(`packages/embedded/src/storage/port.ts`) has one adapter, `NativeStore`
(`packages/embedded/src/storage/native.ts`), over the generated receiver table every artifact
exports. What that table answers typed is consumed typed; never a hand-kept command table per
transport.

One receiver per file. A package entrypoint (`packages/embedded/src/*.ts`) is an exit: no source
file imports one.

## 4. Builders are the only higher-order functions

A builder is a method on a receiver that takes a definition and returns the registered thing to
export. It keeps no state and is never a free `buildX`.

**Canonical: `Replicated`, `packages/embedded/src/server/replicated.ts`:**

```ts
export class Replicated<
  DataModel extends GenericDataModel,
  Reached extends GenericDataModel = DataModel,
> {
  readonly query: Builder<
    EmbeddedQueryCtx<DataModel>,
    GenericQueryCtx<DataModel>,
    "query",
    "public"
  > = (definition) =>
    this.registrar.query(queryGeneric, this.installation, Replicated.define(definition));
  ...
}
```

## 5. Decoders, not predicates; getters for derived state

A check on untrusted input is a decoder that returns the typed value or `undefined`; a wire
decoder throws a typed refusal instead. It is `X.decode` when `X` is a class, `decodeX` when `X` is
a record or union. There is no `is*`, `normalize*`, `to*` or `from*`. Derivable state is a getter on
its owner.

```ts
// packages/embedded/src/component/replicaid.ts
export class ReplicaId {
  static decode(this: void, input: string): string | undefined {
    return /^[0-9a-f]{32}$/.test(input) && input !== "00000000000000000000000000000000"
      ? input
      : undefined;
  }
}
// packages/embedded/src/schema/shape.ts: a union's decoder
export function decodeShape(value: unknown): Container | undefined { ... }
// packages/embedded/src/client/change.ts: derived state is a getter
get empty(): boolean { return this.tables.size === 0; }
```

Instead of `isReplicaId(x): x is string` (**enforced** for exported functions and methods:
`no-type-predicate-export`), `normalizeId(x)`, `toShape(x)`, `validatorJson(x)` (it is
`encodeValidator`), `change.isEmpty()`. A check that throws is `ensure` (`ensureReplicatedTable`),
never `assert` (**enforced**: `no-assert-fn`).

## 6. A long-lived process is a state machine

A class with a private `state` union and transition methods, never a closure holding locals. Each
variant holds only its own data, so a combination that makes no sense cannot be built, and a
switch on `state.kind` is exhaustive.

**Canonical: `Peer`, `packages/embedded/src/storage/peer.ts`:** the endpoint exists only while
the peer is open.

```ts
type PeerState = { kind: "closed" } | { kind: "open"; endpoint: NativeEndpoint };
export class Peer {
  private state: PeerState = { kind: "closed" };
  listen(...): void { if (this.state.kind === "open") return; ...; this.state = { kind: "open", endpoint }; }
  unlisten(): void { if (this.state.kind !== "open") return; const { endpoint } = this.state; this.state = { kind: "closed" }; endpoint.close(); }
}
```

Its doc comment states the events that end each state (Principle 3): elapsed time never decides
an outcome, and every wait ends on its event. The union is the only place a phase lives
(`docs/spec/principles.yaml`, Explicit): no `boolean`, `| undefined` field, counter or sentinel
beside it (`closed`, `pending`, `promise?`, `#through = -1`), no captured `let` or module `let`
holding it, and a wait is a variant holding what ends it (`{ kind: "asked"; id }`, an answer for
another id stale and dropped). `vp run shape` reports the shapes a pattern sees (the `explicit-*`
rules in `.ast-grep/rules`).

- **Close is a lifecycle, not a flag.** A handle that closes goes `open`, then
  `{ kind: "fenced"; done: Promise<void> }` (the close fenced commits at its target), then
  `closed`; a failure goes to `{ kind: "ended"; error }` and keeps whatever close must still free.
  A second `close` awaits `done`, never returns early, and the refusal a call gets is read off the
  state (`docs/spec/storage/close.md`, Settled).
- **Observers read a `Signal<State>`**, never a flag mirrored for them.

## 7. Lifecycle and state ownership

Lifecycle is `open` and `close`; a class holding a resource implements `Symbol.asyncDispose`
(`packages/embedded/src/client/client.ts`). No module-level state, no side table (`WeakMap` from a
value to its data): what belongs to a value is a field on it (**enforced**: `explicit-module-ts` for
a module `let` a function writes, `no-side-table` for an empty module `Map` or `Set`). A module Convex registers functions from
exports `experimental_reuseContext = true`, so it holds no request-dependent value
(`docs/engineering/shape.yaml`, State).

## 8. Types are the boundary

No `any`, non-null `!` or value `as`. Types flow from the schema, the generated contracts and
decoders; where they do not line up, change the code. `as const` and `satisfies` are fine.

A cast through `unknown` (**enforced**: `no-double-cast`) and a cast of `fieldValue`, which is
typed from the document it reads (**enforced**: `no-fieldvalue-cast`), are refused.

Not enforced by a gate: about 200 casts in `src` are debt, most of them `xs[i] as T` index narrowing under
`noUncheckedIndexedAccess` (`packages/embedded/src/lib/digest.ts`). The hook
reports a file whose cast count rises above the lane's base. Narrow with a check (`const x =
xs[i]; if (x === undefined) throw ...`) or restructure the loop; never add a cast across a
boundary (a JSON body, a message frame, a store answer): decode it.

## 9. Errors are typed

`packages/embedded/src/lib/error.ts` is the one place that constructs an `Error` (**enforced**:
`no-untyped-error`). Device code throws an `EmbeddedError` subclass with its `EmbeddedErrorCode`
(`EmbeddedInvalidArgumentError`, `EmbeddedInadmissibleError(refusal)`, `EmbeddedInvariantError`);
deployment code throws the `ConvexError` its helpers build (`hostedError`, `inadmissible`,
`capabilityRefused`). Where Convex answers the same input with a documented error, keep Convex's
text. A new error code is the owner's decision (`docs/spec/errors/codes.yaml`). A site that must rebuild an
untyped error carries `// oxlint-disable-next-line shape/no-untyped-error` under a comment giving
its reason.

## 10. Time, hosts, and one implementation

- Read time only through `packages/embedded/src/lib/time.ts` (`getTimerTime`, `getWallTime`)
  (**enforced**: oxlint `no-restricted-properties` on `Date.now`, `performance.now` and
  `performance.timeOrigin`, and `no-bare-date` on `new Date()`).
  A wait ends on its event (a reply, a socket's close, `online`, a lock grant, a message, a store
  completion), never a timeout, poll, probe or zero-delay yield (**enforced**: `no-microtask-yield`
  on `queueMicrotask` and `setImmediate` outside the three yields by design).
- Code the React Native host reaches runs on Hermes: no `toSorted`/`toReversed`/`toSpliced`,
  no `Blob.arrayBuffer`/`stream`, `Object.groupBy` (**enforced**: oxlint
  `no-restricted-properties`).
- Each behaviour has one implementation. The engine is `crates/sequence`;
  `packages/embedded/src/sequence` ports only what the component still runs in TypeScript, held to
  one output by `--race gates --rows parity`, and a change to that part is a change to both. A "reference" or "oracle" copy is dead code
  (**enforced** for what nothing imports: `vp run dead`). Small helpers are shared, not copied: a
  three-way order is `compare` (`packages/embedded/src/lib/compare.ts`; **enforced**:
  `no-three-way-ternary`).
- Where Convex's own algorithm is the specification (search ranking, `.filter`), run it as Convex
  does, word for word, citing the upstream file and commit.
- No path is quadratic (Principle 7). A loop inside a loop over two sizes that can both grow is a
  bug, never a slow path.

## 11. Comments say what the code cannot

A comment states a constraint, an invariant, a reason a stranger approach was chosen, or a
reference (a law, an upstream file). It never narrates the next line or the change. Exported
surfaces in `packages/embedded/src` carry doc comments in the style of the file around them; match
the file's density. The hook reports a `//` comment that opens with an imperative or change-log
words, and comments added to a file that had none.

```ts
// Good (packages/embedded/src/storage/artifact.ts): why, which the code cannot say.
// glibc and musl share a platform and arch pair; the addon linked against the other libc
// fails to load, so a Linux host tries the gnu addon and then the musl one.

// Noise:
// Get the targets for this platform
```

## Conventions review

Apply to any TypeScript diff before it counts as done. Report each finding with the file, the line,
the rule and the example above to follow. `vp check` and `vp run shape` cover the enforced rules;
read for the rest. A rule's baseline (the files its `.ast-grep/rules` file `ignores` below
"Baseline") is debt: a diff never adds a file to one, and a diff that fixes a file's last hit
removes it.

1. **Owner.** Is new behaviour a class owning state or a resource, and new data a plain record? Any
   exported object of functions, method bag, module-level `let`, or side table? A class of statics
   alone that is not a value's decoder or codec (`decode`/`encode`)?
2. **Construction.** `new`, or `static open` only where construction does I/O? Any
   `create*`/`build*`/`make*`/`bind*` function, or `static of`/`make`/`init`/`create`?
3. **Names.** One-word receivers composing as `noun.noun.verb`, the lexicon's verbs, one receiver
   per file? A second name for an existing operation?
4. **Boundaries.** Is untrusted input decoded once (`X.decode`, `decodeX`)? Any `is*` predicate,
   exported type predicate, `as`, `as unknown as`, `!` or `any`?
5. **State** (`docs/spec/principles.yaml`, Explicit). Is a long-lived process a class with a
   `state` union, ended by events, not elapsed time, and does a second `close` await the first?
   Read for what no rule sees: two maps or sets keyed alike that must agree (one map of a record),
   a value stored beside the source it derives from (a getter), a method valid only after another
   (a state its variant enables), a sentinel compared in a local (`=== ""` meaning "none"), and a
   check on one thread or task and a write on another.
6. **Errors.** Typed, through `lib/error.ts`, with an existing code and Convex's text where Convex
   has one?
7. **One path.** A second implementation, a fallback, a threshold that switches algorithms, or a
   change to one engine port without the other? A shared helper (`compare`) copied in place?
8. **Cost.** Anything quadratic, or a value translated between shapes no outside party requires?
9. **Spec.** Does the change move a behaviour `docs/spec` states? Then the rule changes in the
   same change (the `spec-map` skill names the file).
10. **Comments.** Each added comment says what code cannot, or it goes.

Flag only what breaks these rules or the change's stated purpose; a style preference is not a
finding.
