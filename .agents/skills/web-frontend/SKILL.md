---
name: web-frontend
description: React and web conventions for Convex Embedded's notes demo (demos/notes/web, and the shared demos/notes/lib it uses with the React Native app) -- the client under ConvexProvider read with Convex's own hooks, owners as classes read through useSyncExternalStore, one composition site, one discriminated state instead of loose booleans, derived values instead of synced state, effects only for external systems with cleanup, reads that load instead of rendering stand-ins (Principle 4), no casts, components generic over their data, and a React review checklist. Use when writing, refactoring or reviewing React components, hooks or browser-side state in demos/notes/web or demos/notes/lib, or reviewing a frontend diff.
---

# Web frontend

Apply `AGENTS.md` and the `code-patterns` skill first: classes, names, decoders, no casts. This
page applies them to React. The demo is also the product's showcase: it uses only the package's
public entrypoints (`@estifanos-sh/convex-embedded/browser`, `/devtools`, `/vite`) and plain
Convex, as an application would, never the package's internals.

## Reads go through Convex's hooks

The client is a drop-in for Convex's `ConvexReactClient`: `main.tsx` wraps the app in
`ConvexProvider client={client}`, and components read and write with `convex/react` as any Convex
app does: `useQuery(api.x, args | "skip")`, `usePaginatedQuery(api.documents.list, {}, {
initialNumItems })`, `useMutation`, `useConvexConnectionState()`. A query's error throws into the
nearest error boundary (`DemoErrorBoundary`, `demos/notes/web/src/startup-error.tsx`), as Convex's
hook throws it. Only what a hook cannot take is wired by hand: a device-only query (`useQuery`
types only Convex references) reads `client.watchQuery` through `useWatch`
(`demos/notes/web/src/lib/use-watch.ts`), and an owner that holds watches outside React (`Body`,
`demos/notes/web/src/lib/body.ts`, over `Pages`, `demos/notes/lib/pages.ts`) uses `watchQuery`.

## Owners are classes; components render

A class owns a resource (a client, a watch, a subscription), a lifecycle (open, close) or an
invariant (a gapless list of pages). Components own rendering, local interaction state,
accessibility and event wiring; they do not own reusable workflows, transport error handling or
record mapping.

**Canonical: `Session`, `demos/notes/web/src/lib/session.ts`**: private `#fields`, one-word verbs
(`open`, `signIn`, `signOut`), a `state` getter and a stable `subscribe` for
`useSyncExternalStore`.

- One composition site: `demos/notes/web/src/lib/client.ts` builds the client and the session
  once; components import the owners, never assemble clients themselves.
- An owner's observable state reaches React through `useSyncExternalStore` with a `subscribe`
  whose identity is stable (a field, or `useCallback` over its true dependencies), and a snapshot
  that returns the same object until the state changes.
- No module-level `let` with free functions around it: that is a class without a name.

## State

- One discriminated state over independent booleans that allow impossible combinations: a
  query is `undefined` while loading, its value, or the error its hook throws, never `isLoading`
  beside `error` beside `value`.
- Derive during render; never mirror props or another state through an effect.
- Actions run in event handlers, not effects. Effects synchronize with external systems only
  (the client, the DOM, BlockNote) and clean up every subscription, observer, timer and frame.
- No writes to refs, owners or module state during render.

## Reads follow Principle 4

- Online, a query answers `undefined` until the deployment's copy lands: render loading, and keep
  the space the content will take. Offline, the store's answer is the whole truth.
- A list is the in-order prefix of loaded pages and grows as pages land (`LoadingMore`); never fill
  gaps with placeholders, optimistic rows or a cached copy that later swaps.
- A collaborative field is a plain value: read it from the query's row and write it back with the
  application's own mutation (`ctx.db.patch`); there is no field API to reach for.
- Show failure as the typed code the error carries (`EmbeddedError.code`), never by matching its
  message.

## Rendering

- Stable identity keys from the data (`document._id`), never an index for a list that reorders.
- No component types defined inside render.
- A shared component is generic over the data it renders; it never takes `unknown` and makes its
  caller cast back.
- Prefer composition (children, slots) over boolean and variant props threaded through layers.
- This app does not run the React Compiler: keep `useMemo`/`useCallback` where an identity is a
  contract (a `subscribe` handed to `useSyncExternalStore`, an effect dependency) or where a
  measurement shows the render cost; remove one that guards nothing.
- Sequence on an owner's completion (a promise, an event), never on a `setTimeout` guessed to
  outlast it.

## No casts

The rule from `code-patterns` holds here: no `as`, `!` or `any`. The demo carries a few as debt
(BlockNote's block types in `demos/notes/web/src/lib/blocks.ts`, `editor-pane.tsx`); a new one is
a finding. Fixes: import the library's or the backend's own type (`Doc<"documents">`,
`Id<"blocks">`, `FunctionReturnType`), decode untrusted input where it enters, narrow with
`instanceof`, and use `satisfies` for literal maps.

## React review checklist

1. **Hooks**: is a read Convex's hook where one takes it, rather than hand-wired?
2. **Owners**: is new reusable behaviour a class with a stable `subscribe`, built at the one
   composition site? Any module state, wrapper object, or component assembling clients?
3. **State**: one discriminated state? Anything derived stored and synced by an effect? An action
   in an effect?
4. **Effects**: does each synchronize with something external and clean up after itself?
5. **Reads**: loading where the deployment's copy has not landed, no stand-in that swaps, lists as
   gapless prefixes, failures by code?
6. **Rendering**: stable keys, no components defined in render, memoization only where an identity
   is a contract or a measurement asked for it?
7. **Types**: any `as`, `!`, `any`, or a component taking `unknown`?
8. **Surface**: only public package entrypoints and plain Convex functions?
