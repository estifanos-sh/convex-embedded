# OPFS

A browser store's durability and hold on its files.

## Written

A page that freezes or hides terminates its worker without a close and loses no acknowledged write: a
commit returns only once its frame is written through the sync access handle, which sets the file's
bytes outside the worker (File System Standard `write()`; Chromium `base::File::Write`, WebKit
`FileHandle::write`, Firefox's file stream), `flush()` only adding power-cut survival.

## Terminated

An unanswered mutation posted to a worker that failed settles indeterminate; one posted to a worker
its page suspended is carried (`runtime/tabs.yaml`, Suspended).

## Unsupported

Without OPFS no store opens: `EMBEDDED_UNSUPPORTED`, naming the failed check.

## Depart

WebKit can grant the store lock before an ended worker closed its access handles, so a page that
leaves (`pagehide`, `freeze`) or suspends tells its worker to `depart`: it closes every handle in that
task, before its lock is released, and ends itself.

## Held

A file a worker that never departed still holds refuses the next open `EMBEDDED_STORAGE`
(`StoreHeldError`), never a raw DOMException.

## Again

The client opens again on the next call or watch, or the page's `online`, `pageshow`, `resume`,
`focus` or visible `visibilitychange`, resubscribing its watches; never on its own.

## Waits

A call made meanwhile waits on that open, or is refused `StoreHeldError` if it met a held file again; a
watch loads until an open answers it.
