---
title: Search
description: Full-text search indexes on the device, ranked with Convex's algorithm over the rows it holds.
---

# Search

A `searchIndex` on a replicated or local table is kept on the device too, and `withSearchIndex`
ranks rows with Convex's own algorithm over the rows the device holds. Its search field may be a
collaborative `e.text()`, for which the bundler writes `convex/embeddedSearch.ts`, the internal
mutation that keeps a plain copy of the text in its row for the deployment's index:

<!-- sample: demos/notes/convex/documents.ts -->

```ts
/** The documents whose collaborative title matches `query`, most relevant first, a page at a time. */
export const search = replicated.query({
  args: { query: v.string(), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(summaryValidator),
  handler: async (ctx, args) => {
    const result = await ctx.db
      .query("documents")
      .withSearchIndex("search_title", (q) => q.search("title", args.query))
      .paginate(pageOptions(args.paginationOpts));
    return { ...result, page: result.page.map(summary) };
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
