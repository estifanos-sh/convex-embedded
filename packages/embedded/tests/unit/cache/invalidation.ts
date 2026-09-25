import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { Change } from "../../../src/runtime/change";
import { ReadCache } from "../../../src/storage/cache";
import type { DocPage, ReadSpec, StoredDoc } from "../../../src/storage/types";
import { localIdForKey } from "../../testkit/id";
import { embedded } from "../../testkit/schema";

/**
 * A write costs the cached reads it can reach. With 1x and 10x cached pages of one table, each
 * one channel's index page of the same size, a write to one channel visits the rows of the pages
 * that could hold it, not every cached page of the table. Red until `ReadCache.apply` finds the
 * pages a row can reach without scanning every page's rows.
 */

const ROWS = 16;

const runtimeSchema = embedded(
  defineSchema({
    messages: defineTable({ channel: v.string(), title: v.string() }).index("by_channel", [
      "channel",
    ]),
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

test("a write visits the cached pages it can reach, not every page of its table", () => {
  const small = visited(10);
  const large = visited(100);
  console.log(
    `cost matrix: cached page rows visited by one write, 10 pages=${small} 100 pages=${large} ` +
      `(${(large / Math.max(small, 1)).toFixed(1)}x)`,
  );
  expect(large, "one write scans every cached page's rows (measured 10x)").toBeLessThanOrEqual(
    small * 2,
  );
});
