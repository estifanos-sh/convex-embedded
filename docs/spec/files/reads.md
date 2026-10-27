# Reads

How a device answers `getUrl` and `get` from the bytes it holds.

## Null

`getUrl` answers `null` only for a missing file, or offline for a hosted file whose bytes have not
arrived.

## Local

While bytes are held `getUrl` answers a device-local URL: `blob:` where object URLs exist, else (iOS,
Android) a `file://` in the store's cache directory, removed when given up, at the store's close, or
by the next process.

## Shared

A file's bytes never change, so reads share live bytes and read the store again only once let go:

| Host        | `get`                                                 | `getUrl`                   |
| ----------- | ----------------------------------------------------- | -------------------------- |
| object URLs | shares a live Blob of the digest (`storage/blobs.ts`) | the same                   |
| iOS         | a Blob mapping one export of the file                 | a hard link to that export |
| Android     | shares a live Blob over the file (`native/blobs.ts`)  | a copy of its own          |

The iOS export lives until nothing links or maps it.

## Heap

On Android a Blob is one Java-heap array, so `get` copies the file once, and a file the heap's growth
limit cannot hold is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`, naming the limit and size,
writing nothing.
