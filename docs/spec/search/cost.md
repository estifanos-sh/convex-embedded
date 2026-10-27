# Cost

What a device search and a searched write read and write, and how the index is keyed.

## Search

A search reads each candidate term's document frequency (spelled terms, then the last token's
prefixes in byte order until the first `64 − spelled − filters` some row holds), the scored terms'
postings, each named row's head, the totals and the returned rows, never the table. A mutation's also
re-tokenizes (or renders) each stored row it staged over, for the terms it counts out.

## Merge

Postings merge in row order a chunk of each at a time, holding only the best 1024 rows, so memory is
the terms and those rows.

## Write

A row's write costs its own terms; one leaving the searched field, filters and creation time unchanged
touches no index key. A rewrite moves only terms whose frequency changed.

## Keys

| Key           | Value                                                                    |
| ------------- | ------------------------------------------------------------------------ |
| `[term][row]` | frequency                                                                |
| `[term]`      | rows holding it                                                          |
| `[row]`       | id, creation time, length, filter values (varints); no list of its terms |

Every frequency, count, length and width is a varint.

## Number

A row is its number, taken at insert beside the table's row count (no extra key) and stored after its
creation time, so a rewrite or delete finds its keys by the row read it already does, and a query
learns ids from heads. A number is never reused, even once the table is empty; rows, index entries and
creation order stay keyed by id.

## Retokenize

A rewrite or delete tokenizes the replaced row's stored bytes with the one function that indexed it,
so it finds exactly the terms the index holds.

## Bloom

Postings are read only by ranges and an edit's point reads, so Bloom filters leave them out, as index
entries and the creation order.
