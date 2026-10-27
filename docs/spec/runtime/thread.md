# Thread

A Node or Bun client's worker thread.

## Worker

A Node or Bun client runs its store, handlers and replication on a `worker_threads` Worker it owns; its
main thread posts each call and watch there, as a page does, and answers token requests by id.

## Close

The worker ends only by the client's close, answered once the store closed, then exits on its own.

## Failure

A failing worker (`error`, `messageerror`, an unasked exit) fails the client `EMBEDDED_RUNTIME`,
settling every held request at once, a posted mutation as indeterminate.
