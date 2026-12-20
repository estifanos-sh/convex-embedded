# Opfs

A browser store's durability and hold on its files.

## Written

A page that freezes or hides terminates its worker without a close and loses no acknowledged write: a
commit returns only once its frame is written through the sync access handle, which sets the file's
bytes outside the worker (File System Standard `write()`, which sets the file's binary data;
Chromium `base::File::Write`, WebKit `FileHandle::write`, Firefox's file stream), `flush()` only
adding power-cut survival: it transfers the cached modifications to the storage device, and
`close()` does not (File System Standard, `flush()` and `close()`'s note to flush first,
https://fs.spec.whatwg.org/#dom-filesystemsyncaccesshandle-flush), so a fence flushes before a
departing worker closes its handles (storage/durability.md, Commit).

## Terminated

An unanswered mutation posted to a worker that failed settles indeterminate; one posted to a worker
its page suspended is carried (`runtime/tabs.yaml`, Suspended).

## Unsupported

Without OPFS no store opens: `EMBEDDED_UNSUPPORTED`, naming the failed check.

## Depart

WebKit can grant the store lock before an ended worker closed its access handles, so a page that
leaves (`beforeunload`, `pagehide`, `freeze`) or suspends tells its worker to `depart`: it closes every
handle in that task, before its lock is released, and ends itself. `beforeunload` is the earliest
of them: a reload that tells its worker only at `pagehide` can end it before it handled the message.
A page that stays after `beforeunload` (the unload was cancelled) runs a worker again on its next
`focus`, `pointerdown`, `keydown` or visible `visibilitychange`, as on `pageshow`.

## Reset

A reset deletes the store through the core, as every host's does: once its leader closed, the
worker acquires the store's files again, instantiates a module of its own, so one the closed store
trapped in deletes nothing, and the core takes the manifest, then empties every file of the pool
and the outbox (OPFS removes no entry a sync access handle holds, and an empty file opens as a
fresh one). The host then removes what it kept beside the store: its list of pack files and its
slots. A page whose store never opened in a worker removes the files by their declared names
itself.

## Held

A file a worker that never departed still holds refuses the next open `EMBEDDED_STORAGE`
(`StoreHeldError`), never a raw DOMException.

## Again

The client opens again on the next call or watch, on the page's `online`, `pageshow`, `resume`,
`focus`, `pointerdown`, `keydown` or visible `visibilitychange`, or on hearing a leader of its scope,
which it asks after once as it is refused, for one that took the store found its files free;
resubscribing its watches. A page alone in its scope that hears none of these stays held, as a reload does whose
old worker ended before it handled `depart`: no event says an ended worker's handles closed, for the
worker's own end, the store lock changing hands and a message of the leaving page each come
before or without that, and a lock asked again is granted at once, which would be a poll
(principles.Events). Its local status reads failed `StoreHeldError`, its writes stay kept and its
warning stands.

## Evicted

A browser may evict an origin's storage that is not persisted (`runtime/client.yaml`, Persisted), its
OPFS files and its IndexedDB together. The store's key goes with it, held in the IndexedDB slot
beside the store (`sync/keys.yaml`, Slot), so an evicted store reopens as a first launch on the
device: empty, under fresh keys, its unsent writes gone with it, and nothing left on the device that
tells it from one. Only the deployment, which held the replica the device had before, can notice the
loss; the device does not try.

## Waits

A call made meanwhile waits on that open, or is refused `StoreHeldError` if it met a held file again; a
watch loads until an open answers it.
