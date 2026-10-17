---
name: code-patterns
description: Convex Embedded's TypeScript conventions shown by canonical examples from this repository, each beside the anti-pattern it replaces -- behaviour as a class and data as a record, `static open` as the one factory, `noun.noun.verb` receivers, one receiver per file, builders as the only higher-order functions, decoders instead of `is*` predicates, getters for derived state, explicit state machines, `Signal<T>`, typed errors from `lib/error.ts`, time through `lib/time.ts`, no casts -- plus the conventions-review checklist. Use whenever you write, edit, refactor or review TypeScript in packages/embedded, scripts/ or demos/ (a new class or module, a decoder of untrusted input, a component or server function, a bench program), or review any TypeScript diff, even when the task does not mention conventions.
---

# Code patterns

The normative text is `docs/laws/shape.md` (and `docs/laws/lexicon.md` for names); this skill shows
it in our code. When new code has no obvious shape, open the file named beside the closest example
and copy its shape. What a check holds is marked **enforced**: `vp check` and `vp run shape` fail
on it, and the per-edit hook (`scripts/hooks/conventions.ts`) reports it when you save. The rest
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
  constructor(private value: T, private readonly deferred = false) {}
  get(): T { return this.value; }
  get observed(): boolean { return this.listeners.size > 0; }
  subscribe(listener: Listener<T>): () => void { ... }
  write(next: T): void { ... }
}
```

Every observed value is a `Signal<T>`; a port exposes `Source<T>` (its `subscribe` side). Never a
second event emitter or listener set.

Instead of:

```ts
export const Rows = { read: (...) => ..., write: (...) => ... }; // enforced: no-namespace-object
export function createRowsReader(store: Store) { return { read() {...} }; } // a method bag
let current: Partition | undefined; // module state: make it a field on its owner
```

## 2. Construction is `new`; the one factory is `static open`

`static open(...)` exists only where construction does I/O, and it returns the instance. There are
no `createX`, `buildX`, `bindX` or `makeX` functions; `create` is reserved for persisted entities
(`rows.create`, `revisions.create`).

**Canonical: `Artifact.open`, `packages/embedded/src/storage/artifact.ts`** (loads the addon, then
`Artifact.decode` checks it speaks this package's contracts); also `Bundle.open`
(`packages/embedded/src/bundler/bundle.ts`), `WasmArtifact.open`
(`packages/embedded/src/browser/artifact.ts`).

## 3. Receivers compose as `noun.noun.verb`

Receivers are one-word nouns; nouns are fields; a call reads `client.connection.subscribe`,
`store.field.read`, `watch.open`. Shared runtime state is built once and handed whole, never as a
bag of callbacks.

**Canonical: `Core`, `packages/embedded/src/runtime/core.ts`**: the store, schema, registry, ids
and the two serialization points, built once by the runner and handed to each executor. One
composition root, `new ConvexEmbeddedClient(options)` (per host: `packages/embedded/src/browser.ts`,
`packages/embedded/src/node/client.ts`), builds the tree; collaborators arrive through
constructors.

Ports are interfaces and adapters are classes that `implements` them: `StoreBinding`
(`packages/embedded/src/storage/binding.ts`) has one adapter, `NativeStore`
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
export class Replicated<DataModel extends GenericDataModel> {
  readonly query: Builder<EmbeddedQueryCtx<DataModel>, "query", "public"> = (definition) =>
    this.registrar.query(queryGeneric, this.installation, definition);
  ...
}
```

## 5. Decoders, not predicates; getters for derived state

A check on untrusted input is a decoder that returns the typed value or `undefined`; a wire
decoder throws a typed refusal instead. It is `X.decode` when `X` is a class, `decodeX` when `X` is
a record or union. There is no `is*`, `normalize*`, `to*` or `from*`. Derivable state is a getter on
its owner.

```ts
// packages/embedded/src/component/replicas.ts
export class ReplicaId {
  static decode(this: void, input: string): string | undefined {
    return /^[0-9a-f]{32}$/.test(input) && input !== "0".repeat(32) ? input : undefined;
  }
}
// packages/embedded/src/runtime/runner.ts: a union's decoder
export function decodeStanding(input: unknown): Standing | undefined { ... }
// packages/embedded/src/runtime/change.ts: derived state is a getter
get empty(): boolean { return this.tables.size === 0 && this.rows.size === 0; }
```

Instead of `isReplicaId(x): x is string`, `normalizeId(x)`, `toStanding(x)`, `change.isEmpty()`.

## 6. A long-lived process is a state machine

A class with a `state` union and transition methods, never a closure holding locals.

**Canonical: `Recovery`, `packages/embedded/src/browser/recovery.ts`:**

```ts
type RecoveryState = { kind: "idle" } | { kind: "armed"; silence: Timeout } | { kind: "closed" };
export class Recovery {
  state: RecoveryState = { kind: "idle" };
  ...
}
```

Its doc comment states the events that end it (Principle 3): elapsed time never decides an
outcome, and every wait ends on its event. Its one timer, for a socket silent too long, exists
only because a half-open socket raises none, and says so.

## 7. Lifecycle and state ownership

Lifecycle is `open` and `close`; a class holding a resource implements `Symbol.asyncDispose`
(`packages/embedded/src/runtime/client.ts`). No module-level state, no side table (`WeakMap` from a
value to its data): what belongs to a value is a field on it. Every component function module
exports `experimental_reuseContext = true` (`packages/embedded/src/component/rows.ts`), which is
sound only because no module keeps state.

## 8. Types are the boundary

No `any`, non-null `!` or value `as`. Types flow from the schema, the generated contracts and
decoders; where they do not line up, change the code. `as const` and `satisfies` are fine.

Not enforced by a gate: about 260 casts are debt, most of them `xs[i] as T` index narrowing under
`noUncheckedIndexedAccess` (`packages/embedded/src/sequence/tree.ts`, `lib/digest.ts`). The hook
reports a file whose cast count rises above the lane's base. Narrow with a check (`const x =
xs[i]; if (x === undefined) throw ...`) or restructure the loop; never add a cast across a
boundary (a JSON body, a message frame, a store answer): decode it.

## 9. Errors are typed

`packages/embedded/src/lib/error.ts` is the one place that constructs an `Error` (**enforced**:
`no-untyped-error`). Device code throws an `EmbeddedError` subclass with its `EmbeddedErrorCode`
(`EmbeddedInvalidArgumentError`, `EmbeddedInadmissibleError(refusal)`, `EmbeddedInvariantError`);
deployment code throws the `ConvexError` its helpers build (`hostedError`, `inadmissible`,
`capabilityRefused`). Where Convex answers the same input with a documented error, keep Convex's
text. A new error code is the owner's decision (`docs/laws/errors.md`). A site that must rebuild an
untyped error carries `// ast-grep-ignore: no-untyped-error` and its reason.

## 10. Time, hosts, and one implementation

- Read time only through `packages/embedded/src/lib/time.ts` (`getTimerTime`, `getWallTime`)
  (**enforced**: oxlint `no-restricted-properties` on `Date.now` and `performance.timeOrigin`).
  A wait ends on its event (a reply, a socket's close, `online`, a lock grant, a message, a store
  completion), never a timeout, poll, probe or zero-delay yield.
- Code the Expo host reaches runs on Hermes: no `toSorted`/`toReversed`/`toSpliced`
  (**enforced**: `no-array-copy-methods`), no `Blob.arrayBuffer`/`stream`, `Object.groupBy`
  (**enforced**: `no-hermes-gap`).
- Bench subjects and rival engines (Turso, Yjs, Loro, Automerge, Diamond Types) never reach shipped
  code (**enforced**: `no-bench-subject-import`).
- Each behaviour has one implementation. The engine has two ports and no third:
  `packages/embedded/src/sequence` and `crates/sequence`, held to one output by `--race merge`. A
  change to one is a change to both. A "reference" or "oracle" copy is dead code
  (**enforced** for what nothing imports: `vp run dead`).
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
read for the rest.

1. **Owner.** Is new behaviour a class owning state or a resource, and new data a plain record? Any
   exported object of functions, method bag, module-level `let`, or side table?
2. **Construction.** `new`, or `static open` only where construction does I/O? Any
   `create*`/`build*`/`make*`/`bind*` function?
3. **Names.** One-word receivers composing as `noun.noun.verb`, the lexicon's verbs, one receiver
   per file? A second name for an existing operation?
4. **Boundaries.** Is untrusted input decoded once (`X.decode`, `decodeX`)? Any `is*` predicate,
   `as`, `!` or `any`?
5. **State.** Is a long-lived process a class with a `state` union, ended by events, not elapsed
   time?
6. **Errors.** Typed, through `lib/error.ts`, with an existing code and Convex's text where Convex
   has one?
7. **One path.** A second implementation, a fallback, a threshold that switches algorithms, or a
   change to one engine port without the other?
8. **Cost.** Anything quadratic, or a value translated between shapes no outside party requires?
9. **Laws.** Does the change move a behaviour `docs/laws` states? Then the law changes in the same
   change (the `embedded-laws` skill names the file).
10. **Comments.** Each added comment says what code cannot, or it goes.

Flag only what breaks these rules or the change's stated purpose; a style preference is not a
finding.
