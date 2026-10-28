# Hosted

How a file created on the deployment or another device reaches a device, and when it leaves.

## Rows

A file reaches a device through the rows naming it: a held page discloses every file its rows type
`v.id("_storage")` at any validator depth (`v.object`, `v.record`, `v.array`, `v.union`,
`v.optional`; compiled once per table, `schema/id.ts` `Walk`), and the deployment answers its
metadata and a URL, which authorizes nothing more.

## Install

The device checks the bytes' size and sha256 and installs blob and metadata in one commit under the
row reference's mapped id. Online a query reading it loads until then; offline it reads as held.

## Hash

The page's run reads every file its rows name, so a delete on the deployment re-runs its watch and
takes the file off every device; a row's member hash covers its files (`sync/pages.yaml`, Hash).

## Carried

An answer names a file (metadata and URL, or `null` once gone) only with a row it carries, so
unchanged rows cost nothing, a delete changes every naming row, and a file always arrives whole with
its row.

## Walk

A row's walk reads only subtrees its validator types an id in, each once; a table typing none is not
read.

## Union

Where a union types both `v.string()` and `v.id("_storage")`, a string is a file only if it is a
deployment storage id (`normalizeId`).

## Leaves

The device keeps each held row's files, written with the row; a file leaves with its bytes, its id
still mapped, only once no held page's row names it. A file this device stored that no held row named
stays until its delete, uploaded or not.

## Downloads

A read appends (`transfer.append`) only while its issuing driver awaits it: a socket loss abandons
it, an append after its driver ends is refused. Reads run beside the driver, a walk taking waiting
files once, front to end, one at a time (`driver/downloads.rs`), so a failing one never blocks those after it;
it waits for the next walk, after the reconnect clock.
