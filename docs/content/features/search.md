---
title: Search
description: Full-text and vector search indexes on the device, answered with Convex's algorithms over the rows it holds.
---

A `searchIndex` on a replicated or local table is kept on the device too, and `withSearchIndex`
ranks rows with Convex's own algorithm over the rows the device holds. Its search field may be a
collaborative `e.text()`; a rich text (`e.rich()`) is no search field, and the schema refuses it
`EMBEDDED_DEFINITION`:

<!-- sample: demos/notes/convex/pages.ts -->

```ts
/**
 * A space's pages whose title matches `query`, most relevant first, a page at a time. A private
 * space's titles are sealed and its pages' `text` empty, so they match nothing here: the device
 * searches what it opened (`lib/workspace.ts`).
 */
export const search = replicated.query({
  args: { space: v.id("spaces"), query: v.string(), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(pageRow),
  handler: async (ctx, { space, query, paginationOpts }) => {
    await member(ctx, space, "viewer");
    return await ctx.db
      .query("pages")
      .withSearchIndex("search_title", (q) => q.search("text", query).eq("space", space))
      .paginate(paginationOpts);
  },
});
```

Every answer reads one state of the store, as a Convex query reads one timestamp. Iterating a
search reads its rows in growing chunks at the state its ranking read, so a loop that stops at
the first match reads about one row; a write that moves rows it already took makes the query run
again rather than answer from two states. Scores use the statistics of the rows each side holds,
so a device holding part of a table matches the same rows as the deployment but can rank them
differently. A search page is not bounded by `maximumRowsRead` or `maximumBytesRead`, as in
Convex.

## Vector search

A `vectorIndex` on a replicated or local table is kept on the device too, and an action's
`ctx.vectorSearch` answers it over the rows the device holds, offline included:

```ts
export const similar = action({
  args: { embedding: v.array(v.float64()), space: v.id("spaces") },
  handler: async (ctx, { embedding, space }) => {
    return await ctx.vectorSearch("pages", "by_embedding", {
      vector: embedding,
      limit: 16,
      filter: (q) => q.eq("space", space),
    });
  },
});
```

The device ranks every row the filter admits by cosine similarity and returns the true top
`limit`, ties in one order on every device, where the deployment's index may skip a near
neighbour in a large table. `limit`, `filter`, the dimensions and every refusal are Convex's. A
search reads the vectors of the rows its filter admits, and a write touches only its own row's
vector. A vector index over a sealed field is refused, as any index over one is.

## Further reading

- Convex's [full text search](https://docs.convex.dev/search/text-search), the ranking the device
  reproduces.
- Convex's [vector search](https://docs.convex.dev/search/vector-search), the API the device
  answers.
- [Pagination](../guide/functions.md#pagination) on the device.
