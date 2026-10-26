---
title: Errors
description: Every error code Convex Embedded throws, what it means, and how to branch on it.
---

# Errors

Every error the package throws is an `EmbeddedError` with a stable `code`; the deployment throws a
`ConvexError` whose `data.code` is the same code. Branch on the code, never on the message. An
application's own error is rethrown as its handler threw it, and a `ConvexError` its handler threw
on the deployment keeps its `data`, as Convex keeps it. On iOS a coded failure of a call or
`flush()` or `close()` is `ClientError.EmbeddedError(msg:code:refusal:)`, and a subscription
fails with it too; on Android it is a `ServerError` carrying `code` and `refusal`, from a call,
`flush()`, `close()` or a subscription alike.

The demo's error boundary branches on the code of a store that failed to open and offers to reset
it:

<!-- sample: demos/notes/web/src/startup-error.tsx -->

```tsx
function OlderStoreNotice(): ReactElement {
  const [confirming, setConfirming] = useState(false);
  const [resetting, setResetting] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const reset = async () => {
    setResetting(true);
    try {
      await client.reset();
      location.reload();
    } catch (error) {
      setFailure(error instanceof Error ? error.message : String(error));
      setResetting(false);
    }
  };
```

| Code                            | Means                                                                                                                                                                   |
| ------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `EMBEDDED_INVALID_ARGUMENT`     | the call passed input the API does not accept; the message keeps Convex's text where Convex documents one. A refused capability's `refusal` names why                   |
| `EMBEDDED_INADMISSIBLE`         | a write crossed a bound; `refusal` (`limitExceeded`) names it, on the device and the deployment alike                                                                   |
| `EMBEDDED_FIELD_PENDING`        | a collaborative field not yet on the device, read offline or written; it works once a query has loaded it                                                               |
| `EMBEDDED_REJECTED`             | the deployment's run of a replicated mutation threw; `data` is the `ConvexError` data it threw, and the device kept a `rejected` revision                               |
| `EMBEDDED_REPLAY_RECLAIMED`     | the deployment already settled the write under a copy of this store; it was archived, not applied                                                                       |
| `EMBEDDED_UNSUPPORTED`          | something of Convex's surface the device cannot honour: a refused option, a browser without OPFS, a replicated function reaching a table not replicated                 |
| `EMBEDDED_OFFLINE`              | a hosted call with no deployment configured, or a hosted action the deployment cannot be reached for                                                                    |
| `EMBEDDED_DEPENDENCY_FAILED`    | a hosted call names a local id no pending write will ever map to the deployment                                                                                         |
| `EMBEDDED_HOSTED_INDETERMINATE` | the client closed after a socket took a hosted mutation or action and before its answer; the deployment may have run it                                                 |
| `EMBEDDED_CLOSED`               | a call or `flush()` after `close()` on every host, or a hosted query the close ended                                                                                    |
| `EMBEDDED_NOT_OPEN`             | a browser, Node or Bun call before the client's worker started (iOS and Android open their store on the first call, React Native with the client, so have no such call) |
| `EMBEDDED_STORE_INCOMPATIBLE`   | the store holds an outbox of unsent writes this version cannot read; `reset()` it                                                                                       |
| `EMBEDDED_COMMIT_INDETERMINATE` | a durable sync failed; the commit may or may not have landed, and the reopened store decides                                                                            |
| `EMBEDDED_STORE_ENDED`          | the call reached a store that had ended and did nothing; issue it again once the store has reopened                                                                     |
| `EMBEDDED_STORAGE`              | the local store could not open or commit                                                                                                                                |
| `EMBEDDED_RUNTIME`              | the device-local runtime could not start or has failed, a worker or tab running another version of the application among them                                           |
| `EMBEDDED_REPLICATION`          | replication failed, or the deployment refused a held query's page, while local work goes on                                                                             |
| `EMBEDDED_PROTOCOL_MISMATCH`    | the device's wire contract differs from the deployment's: deploy the functions the app was built with                                                                   |
| `EMBEDDED_DESYNC`               | the deployment disclosed what this replica cannot resolve                                                                                                               |
| `EMBEDDED_DEFINITION`           | a schema or function definition the runtime cannot use, or an application the bundler cannot build                                                                      |
| `EMBEDDED_SNAPSHOT_STALE`       | a deployment settlement read a stale view older than its own snapshot and wrote nothing; it is adopted by the row's next write                                          |
| `EMBEDDED_INVARIANT`            | a bug in Embedded, to report                                                                                                                                            |

A write past a bound is refused whole and writes nothing; the
[limits](/features/collaborative-fields#limits) give each bound, and the
[guarantees](/features/guarantees) state what an acknowledged write means.
