---
title: Guarantees
description: What local storage promises when a write is acknowledged, and the errors that say when it cannot.
---

# Guarantees

## Acknowledged writes are durable

A local write the runtime acknowledges survives a crashed tab, a killed process, or a power
cut. Reopening the store finds every acknowledged transaction whole, and never part of one.

## A failed durable sync ends the store instance

When storage reports that a durable sync failed, the runtime does not retry the sync. The
operating system may already have dropped the pages it could not write, so a retry could report
success for data that is gone. Instead the store instance ends and the runtime reopens the same
storage. Nothing is deleted.

Two error codes describe the failure:

| Code                            | Raised by                                                                     | Meaning                                                            |
| ------------------------------- | ----------------------------------------------------------------------------- | ------------------------------------------------------------------ |
| `EMBEDDED_COMMIT_INDETERMINATE` | The commit whose sync failed                                                  | The commit may or may not have landed. The reopened store decides. |
| `EMBEDDED_STORE_ENDED`          | Every later call on the ended instance: reads, mutations, fences, checkpoints | The call did nothing. Issue it again once the store has reopened.  |

A mutation that failed with either code can be retried under the same mutation id. The reopened
store's mutation ledger runs it at most once.

```ts
import { EmbeddedError } from "@estifanos-sh/convex-embedded/browser";

try {
  await client.mutation(api.documents.write, args);
} catch (error) {
  if (error instanceof EmbeddedError && error.code === "EMBEDDED_STORE_ENDED") {
    // The store is reopening; this call did not run.
  }
}
```
