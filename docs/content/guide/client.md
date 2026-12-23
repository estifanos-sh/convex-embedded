---
title: Client
description: The ConvexEmbeddedClient's members, how its reads answer, its connection state, authentication, and its platform options.
---

<!-- sample: demos/notes/web/src/lib/client.ts -->

```ts
export const client = new ConvexEmbeddedClient(import.meta.env.VITE_CONVEX_URL, options);
```

The client is Convex's `ConvexReactClient` to `ConvexProvider`, the `convex/react` hooks
(`useQuery`, `useMutation`, `useAction`, `usePaginatedQuery`, `useConvexConnectionState`),
`@convex-dev/react-query`'s `ConvexQueryClient` and auth providers that call `setAuth`. It has
Convex's members, and a few of its own:

| Member                                                | Does                                                                                                                                                                                       |
| ----------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `open()`                                              | opens the local store and starts replication; resolves once local work can run (a call opens it too)                                                                                       |
| `query(ref, args)`, `mutation(ref, args, options?)`   | run a function where it is placed: on the device, or on the deployment                                                                                                                     |
| `action(ref, args)`                                   | runs a local action on the device, or a hosted Convex action on the deployment                                                                                                             |
| `watchQuery(ref, args)`                               | Convex's `Watch`: `onUpdate(callback)` returns an unsubscriber, `localQueryResult()` reads                                                                                                 |
| `prewarmQuery({ query, args })`                       | holds a query until its first answer                                                                                                                                                       |
| `connectionState()`, `subscribeToConnectionState(fn)` | Convex's `ConnectionState` (below)                                                                                                                                                         |
| `protocol()`, `subscribeToProtocol(fn)`               | `"current"`, or the side behind another wire contract: `"update"`, `"deploy"` or `"rebuild"`, or `"tabs"` while another build's tab leads ([updates](./updates.md#asking-users-to-update)) |
| `failure()`, `subscribeToFailure(fn)`                 | the `{ code, message }` replication stopped by, else `null` (below)                                                                                                                        |
| `paused()`, `subscribeToPaused(fn)`                   | `"token"` while sync waits on a sign-in token, `"identity"` while the deployment has yet to accept it, else `null`                                                                         |
| `peers()`, `subscribeToPeers(fn)`                     | the rooms this device is seated in and how far each member's edits have reached it ([peers](../features/peers.md)), `undefined` until first reported                                       |
| `setAuth(fetchToken, onChange?)`, `clearAuth()`       | authentication, as Convex's (below)                                                                                                                                                        |
| `url`, `logger`                                       | the deployment's URL (`EMBEDDED_OFFLINE` with none) and the client's logger, as Convex's                                                                                                   |
| `trace.subscribe(listener)`                           | every diagnostic span the client and its runtime produce                                                                                                                                   |
| `flush()`                                             | resolves once every write committed before it survives a power cut                                                                                                                         |
| `onUpdate(query, args, callback, onError?)`           | `ConvexClient`'s: calls back with each result, returns its `Unsubscribe`                                                                                                                   |
| `getAuth()`                                           | `ConvexClient`'s: the token the client last read from its provider and its claims                                                                                                          |
| `clear()`                                             | drops the signed-in user's stored rows; unsent writes stay and sync (below)                                                                                                                |
| `reset()`                                             | deletes the whole local store and opens it again empty (below)                                                                                                                             |
| `close()`, `[Symbol.asyncDispose]()`                  | lets accepted mutations commit, then closes; idempotent                                                                                                                                    |

## Reads

Reads are deterministic. While replication is online, a query or watch answers once the
deployment's copy of what it reads has landed on the device, and loads (`undefined`, as Convex's
`useQuery`) until then; offline it answers from the local store, which is then the device's whole
truth. A `usePaginatedQuery` list is its pages, whole and in order, up to the first still loading.

A device holds a row only while a query it holds returns it whole, or its own pending write stands
on it ([What a device holds](./functions.md#what-a-device-holds)). A collaborative field no held query has read is held as a manifest: it loads online and is
refused `EMBEDDED_UNHELD` offline, never read as empty. The store and the calls it serves
end on an event, never because time passed: a store slow by any amount is waited for.

An answer is read-only, as React already asks of state and props. The next update lands on the
same value, changing only what changed, so an app that mutates an answer in place (`data.sort()`)
sees wrong values until the query answers whole again; copy it first (`[...data].sort()`).

A `mutation`'s `optimisticUpdate` is laid over the client's queries when the call is made, as
Convex's client lays it, for every mutation: a plain Convex mutation, a replicated one and a local
one. The store runs off the page's thread, so the update is what the app shows until the device's
own run, or the deployment's answer, lands. It is dropped in the same update that lands those
answers, and when the call fails.

## Connection state

`connectionState()` is Convex's shape. `isWebSocketConnected`, `hasEverConnected`,
`connectionCount` and `connectionRetries` describe the replication session's socket.
`inflightMutations` counts each write the device committed and the deployment has not yet
settled, from its commit, online or offline, plus each hosted mutation in flight;
`inflightActions` counts hosted actions in flight; `hasInflightRequests` is either being above
zero, and `timeOfOldestInflightRequest` the oldest one's time. So `hasInflightRequests === false`
means no write this device made is still only on it.

Replication stops for good only on what no retry changes: an answer of the deployment's the device
cannot take, or a fault of the sync driver's own. `ConnectionState` has no word for that, so the
client publishes it beside it: `failure()` is an `EmbeddedConnectionError`, `{ code, message }`,
`code` being `EMBEDDED_INVARIANT` for a fault of the driver's own, the store's code for a failure
of the store, and `EMBEDDED_REPLICATION` for the rest ([error codes](../reference/errors.md)), or
`null`; `subscribeToFailure(fn)` calls `fn` with each
change. It holds until the network comes back up or the client starts again, never on a timer.
Meanwhile local reads and writes go on, queries answer from the store, and every write stays on
the device, counted in `inflightMutations`. The notes demo's sync badge reads "Sync stopped" and
shows the code when pressed, from the stance it builds over `client.failure()`:

<!-- sample: demos/notes/lib/stance.ts -->

```ts
if (failure !== null) return { kind: "stopped", unsent, links, code: failure.code };
```

Swift publishes it as `watchFailure()` and Kotlin as `failureFlow`
(`docs/spec/sync/status.yaml, Failed`).

## Authentication

`setAuth(fetchToken, onChange?)` and `clearAuth()` work as Convex's. The device keeps one
partition per signed-in user and one signed out, each with its own rows and writes: a write is
made in the partition of the identity the client runs as, and is pushed once, under that
identity, by that partition's session. Switching users moves the client to the other partition
without touching the one it left, and every query reads the new one.

After `setAuth`, every call and watch waits until the identity is admitted. A token naming the
user the store already holds is admitted offline at once; any other waits for the deployment.
`onChange` is called once per `setAuth`: `true` when an identity is admitted, `false` when the
provider names no one or the deployment refuses its token. `clearAuth` signs out at once and calls
nothing. Until the application first calls either, the client runs as the identity the store last
held, and a store holding a signed-in identity starts no replication session until a provider is
set. The core asks for a token when the deployment needs one, so `onRefreshChange` is never
called.

## Flush, close and reset

A committed write is in the store's file at once; `flush()` and `close()` also sync it to the
disk, and so does each host's lifecycle edge after which its process may be ended without a
close: a page turning hidden, an app moving to the background. A failed sync rejects `EMBEDDED_COMMIT_INDETERMINATE` and reopens the store, which decides
whether the commit landed; calls in the meantime answer `EMBEDDED_STORE_ENDED`.

`reset()` deletes everything this device holds that the deployment may not: unsynced writes,
local tables, revisions only this device keeps, and files not yet uploaded, then the store's key
and, where its host keeps it beside the store, this device's key, so the store opens again empty
under fresh keys. Use it when `open`
fails `EMBEDDED_STORE_INCOMPATIBLE` (an outbox an incompatible version wrote); a store another
version laid out differently needs none, since open empties it and replays its unsent writes. It
works at any time, and calls made while it runs wait for the fresh store.

## Options

Every client takes the deployment's URL first and its options second, as `ConvexReactClient`
does: `new ConvexEmbeddedClient(url, options)`. Beside Convex's client options, each platform's
takes its own:

| Entrypoint      | Options                                                                                                                                                                                                           |
| --------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `/browser`      | none; the bundler supplies the functions and the worker                                                                                                                                                           |
| `/node`, `/bun` | `application` (the generated `convex/_embedded/contract.ts`, which the worker thread loads), `path?` (default `"embedded.store"`), `otel?`                                                                        |
| `/native`       | `path?` (default `"embedded.store"`), `otel?`, `keychainAccessGroup?` (iOS: the Keychain access group the store's key and the device's key live in; Android ignores it); the Metro adapter supplies the functions |

Omit the URL (`undefined`) for a device-only client: hosted calls and `client.url` then fail
`EMBEDDED_OFFLINE`. `otel` is your `@opentelemetry/api` module; every span is mirrored into its tracer.

Of Convex's options, `logger`, `verbose`, `unsavedChangesWarning`,
`skipConvexDeploymentUrlCheck` and `authRefreshTokenLeewaySeconds` work as in Convex: a token is
fetched again, forced, its lifetime less the leeway after the deployment confirmed it.
`webSocketConstructor`, `onServerDisconnectError`, `reportDebugInfoToConvex`, `expectAuth` and
`initialAuthTokenReuse` are not in the options' type, and one passed anyway is refused
`EMBEDDED_UNSUPPORTED`: the replication socket is opened where the store runs, and the core
fetches a token for every connection it authenticates. `prewarmQuery`'s `extendSubscriptionFor` is typed
`never` and refused where passed anyway. `usePaginatedQuery_experimental` is refused the same way; use
`usePaginatedQuery`.

The client also carries `ConvexClient`'s methods from `convex/browser` (`onUpdate`, `getAuth`),
so code written against it runs unchanged. `clear()` drops the signed-in user's stored rows and
keeps the writes not yet sent, which sync; `reset()` erases the whole store and its outbox.

## Further reading

- [Functions](./functions.md), what each call runs and where.
- [Guarantees](../features/guarantees.md), what a resolved write means after a crash or power cut.
- [Peers](../features/peers.md), a session that shares this client's writes with the user's other
  devices.
- [Errors](../reference/errors.md), every code a call can reject with.
- Convex's [`ConvexReactClient`](https://docs.convex.dev/api/classes/react.ConvexReactClient) and
  [authentication](https://docs.convex.dev/auth), whose surface this client keeps.
