import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { Change } from "../../../src/runtime/change";
import { ReadCache } from "../../../src/storage/cache";
import type { DocPage, ReadSpec, StoredDoc } from "../../../src/storage/types";
import { localIdForKey } from "../../testkit/id";
import { Scaling } from "../../testkit/scaling";
import { embedded } from "../../testkit/schema";

/**
 * A write costs the cached reads it can reach. However many cached pages a table holds, each one
 * channel's index page of the same size, a write to one channel visits the rows of the pages that
 * could hold it, not every cached page of the table.
 */

const ROWS = 16;

const runtimeSchema = embedded(
  defineSchema({
    messages: defineTable({ channel: v.string(), title: v.string() }).index("by_channel", [
      "channel",
    ]),
    events: defineTable({ at: v.number() }).index("by_at", ["at"]),
  }),
).runtime;

const counted = { ids: 0 };

function message(key: string, channel: string, time: number): StoredDoc {
  const id = localIdForKey("messages", key);
  const doc: StoredDoc = { _id: id, _creationTime: time, channel, title: key };
  Object.defineProperty(doc, "_id", {
    enumerable: true,
    get: () => {
      counted.ids += 1;
      return id;
    },
  });
  return doc;
}

function visited(pages: number): number {
  const cache = new ReadCache();
  cache.adoptSchema(runtimeSchema);
  for (let channel = 0; channel < pages; channel += 1) {
    const spec: ReadSpec = {
      table: "messages",
      index: "by_channel",
      bounds: [{ kind: "eq", value: `c${channel}` }],
      order: "asc",
    };
    const page: DocPage = {
      cursor: null,
      docs: Array.from({ length: ROWS }, (_, row) =>
        message(`m${channel}-${row}`, `c${channel}`, channel * ROWS + row + 1),
      ),
    };
    cache.writePage(cache.pageSlot(spec), page, spec);
  }
  const written = message("probe", "c0", pages * ROWS + 1);
  const change = Change.batch({
    docWrites: [
      {
        table: "messages",
        id: written._id,
        data: { channel: "c0", title: "probe" },
        cols: [],
        creationTime: written._creationTime,
      },
    ],
    deletes: [],
  });
  counted.ids = 0;
  cache.apply(change);
  return counted.ids;
}

test("a write visits the cached pages it can reach, not every page of its table, as it scales", async () => {
  await new Scaling([Scaling.flat("pages", 10, 20)]).run(8, (shape) => ({
    visited: visited(shape["pages"] ?? 0),
  }));
});

/**
 * A chain of cached pages over one index, each resumed past the page before it, is reached by a
 * write only where the written row's key falls: a write inside the first page drops that page and
 * visits no other, however long the chain, in either order.
 */
function chained(pages: number, order: "asc" | "desc"): { dropped: number; visited: number } {
  const cache = new ReadCache();
  cache.adoptSchema(runtimeSchema);
  const event = (key: string, at: number, time: number): StoredDoc => {
    const id = localIdForKey("events", key);
    const doc: StoredDoc = { _id: id, _creationTime: time, at };
    Object.defineProperty(doc, "_id", {
      enumerable: true,
      get: () => {
        counted.ids += 1;
        return id;
      },
    });
    return doc;
  };
  // Rows at even `at`, ascending or descending, cut into pages of ROWS.
  const rows = Array.from({ length: pages * ROWS }, (_, at) => event(`e${at}`, 2 * at, at + 1));
  const walked = order === "asc" ? rows : rows.toReversed();
  let after: StoredDoc | undefined;
  for (let page = 0; page < pages; page += 1) {
    const docs = walked.slice(page * ROWS, page * ROWS + ROWS);
    const spec: ReadSpec = {
      table: "events",
      index: "by_at",
      order,
      pageSize: ROWS,
      ...(after === undefined
        ? {}
        : { resumeAfterKey: [after["at"] as number, after._creationTime, after._id] }),
    };
    cache.writePage(cache.pageSlot(spec), { cursor: "more", docs }, spec);
    after = docs.at(-1);
  }
  const first = walked[1];
  const at = (first?.["at"] as number) + (order === "asc" ? 1 : -1);
  const written = event("probe", at, pages * ROWS + 1);
  const before = cache.stats().entries.page;
  counted.ids = 0;
  cache.apply(
    Change.batch({
      docWrites: [
        {
          table: "events",
          id: written._id,
          data: { at },
          cols: [],
          creationTime: written._creationTime,
        },
      ],
      deletes: [],
    }),
  );
  return { dropped: before - cache.stats().entries.page, visited: counted.ids };
}

test("a write reaches the cached page whose window holds it, not the pages after it, as it scales", async () => {
  for (const order of ["asc", "desc"] as const)
    await new Scaling([Scaling.flat("pages", 10, 20)], { steady: ["dropped"] }).run(8, (shape) => {
      const { dropped, visited } = chained(shape["pages"] ?? 0, order);
      expect(dropped).toBe(1);
      return { dropped, visited };
    });
});

/**
 * A page read from a cursor stands where that cursor put it, not past a resumed key the read was
 * also handed: a write before that key, inside the page's bounds, reaches the page.
 */
test("a page read from a cursor is not narrowed by a resumed key it did not start past", () => {
  const cache = new ReadCache();
  cache.adoptSchema(runtimeSchema);
  const event = (key: string, at: number): StoredDoc => ({
    _id: localIdForKey("events", key),
    _creationTime: at,
    at,
  });
  const spec: ReadSpec = {
    table: "events",
    index: "by_at",
    order: "asc",
    pageSize: 4,
    cursor: "from",
    resumeAfterKey: [9, 9, localIdForKey("events", "far")],
  };
  cache.writePage(
    cache.pageSlot(spec),
    { cursor: null, docs: [event("a", 2), event("b", 3)] },
    spec,
  );
  const before = cache.stats().entries.page;
  const written = event("w", 1);
  cache.apply(
    Change.batch({
      docWrites: [{ table: "events", id: written._id, data: { at: 1 }, cols: [], creationTime: 1 }],
      deletes: [],
    }),
  );
  expect(cache.stats().entries.page).toBe(before - 1);
});
