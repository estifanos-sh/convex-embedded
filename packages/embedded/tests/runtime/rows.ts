import { type DataModelFromSchemaDefinition, defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test, vi } from "vitest";

import { LocalRunner } from "../../src/runtime/runner";
import type { Span } from "../../src/runtime/trace";
import { defineFunctions } from "../testkit/functions";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";
import { embedded } from "../testkit/schema";
import { files } from "../testkit/context";
import { settings } from "../testkit/merge/history";
import { text } from "../testkit/value";
import { localIdForIndex } from "../testkit/id";
import { Scaling } from "../testkit/scaling";

const schema = defineSchema({
  notes: defineTable({
    title: v.string(),
    draft: v.string().optional(),
    count: v.int64().optional(),
  }).index("by_title", ["title"]),
  tasks: defineTable({ done: v.boolean() }),
});
const functions = defineFunctions<DataModelFromSchemaDefinition<typeof schema>>();
const { mutation, query } = functions.replicated;
const { action } = functions.remote;
const notes = {
  add: mutation({
    args: { title: v.string(), draft: v.string().optional() },
    handler: (ctx, args) => ctx.db.insert("notes", args),
  }),
  get: query({
    args: { id: v.id("notes") },
    handler: (ctx, args) => ctx.db.get(args.id),
  }),
  store: action({
    args: { text: v.string() },
    handler: async (ctx, args) => await files(ctx).store(new Blob([args.text])),
  }),
  drop: action({
    args: { id: v.string() },
    handler: async (ctx, args) => {
      await files(ctx).delete(args.id);
    },
  }),
};

async function runner() {
  const storeSchema = embedded(schema).runtime;
  const store = await openNativeStore(nativeModule().Store, temporaryPath("rows"));
  await store.setup(storeSchema);
  const r = new LocalRunner({ notes }, store, storeSchema);
  const spans: Span[] = [];
  r.trace.subscribe((span) => {
    if (span.end !== undefined) spans.push(span);
  });
  return { r, spans, store };
}

describe("the devtools rows port", () => {
  test("pages an app table and every system table, and names the app tables", async () => {
    const { r, store } = await runner();
    const id = text(await r.mutation("notes:add", { title: "one" }));

    expect((await r.schema.read()).map((table) => [table.name, table.indexes[0]?.fields])).toEqual([
      ["notes", ["title", "_creationTime"]],
      ["tasks", ["_id"]],
    ]);
    expect(await r.rows.read("notes", null)).toMatchObject({
      cursor: null,
      rows: [{ _id: id, title: "one" }],
    });
    for (const table of ["_storage", "_pending_uploads", "_id_mappings", "_scheduled_jobs"]) {
      expect((await r.rows.read(table, null)).cursor).toBeNull();
    }
    expect((await r.rows.read("_id_mappings", null)).rows).toMatchObject([
      { table: "notes", localId: id },
    ]);
    await expect(r.rows.read("nope", null)).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
    );
    await store.close();
  });

  test("a saved document replaces the stored one: a dropped field is gone, not merged back", async () => {
    const { r, spans, store } = await runner();
    const id = text(await r.mutation("notes:add", { title: "one", draft: "keep?" }));

    await r.rows.write("notes", id, { title: "two", count: 3n });
    expect(await r.query("notes:get", { id })).toEqual({
      _id: id,
      _creationTime: expect.any(Number),
      count: 3n,
      title: "two",
    });
    expect(spans.find((span) => span.name === "store.commit")?.attributes).toMatchObject({
      source: "local",
      tables: ["notes"],
    });
    await expect(r.rows.write("notes", id, { title: "x", _id: "notes|other" })).rejects.toThrow(
      "does not match the document id",
    );
    await expect(r.rows.write("_storage", "notes|x", {})).rejects.toThrow(
      "may only write app table rows",
    );
    await store.close();
  });

  test("erases a row once and tolerates a row already gone", async () => {
    const { r, store } = await runner();
    const id = text(await r.mutation("notes:add", { title: "one" }));

    await r.rows.delete("notes", id);
    await r.rows.delete("notes", id);
    expect(await r.query("notes:get", { id })).toBeNull();
    expect((await r.rows.read("notes", null)).rows).toEqual([]);
    await store.close();
  });
});

/**
 * A system table is paged through the store a page at a time: paging through every row reads the
 * store rows past each page's start, never the whole table again for every page, so reading it
 * all costs reads in proportion to its rows, and every row is listed once.
 */
test("paging a system table reads the store a page at a time, as it scales", async () => {
  await new Scaling([Scaling.linear("rows", 150, 300)], { slack: { read: 128 } }).run(
    2,
    async (shape) => {
      const rows = shape["rows"] ?? 0;
      const { r, store } = await runner();
      for (let at = 0; at < rows; at += 1) {
        await store.id.write({
          table: "notes",
          localId: localIdForIndex("notes", at),
          mapping: "local",
          createdTime: at + 1,
          updatedTime: at + 1,
        });
        await store.schedule.write({
          jobId: `job${String(at).padStart(6, "0")}`,
          kind: "mutation",
          name: "notes:add",
          args: {},
          dueTime: at + 1,
          state: "pending",
          createdTime: at + 1,
          updatedTime: at + 1,
        });
      }
      let read = 0;
      const pages = store.id.page.read.bind(store.id.page);
      vi.spyOn(store.id.page, "read").mockImplementation(async (...args) => {
        const page = await pages(...args);
        read += page.length;
        return page;
      });
      const jobs = store.schedule.read.bind(store.schedule);
      vi.spyOn(store.schedule, "read").mockImplementation(async (...args) => {
        const page = await jobs(...args);
        read += page.length;
        return page;
      });
      for (const table of ["_id_mappings", "_scheduled_jobs"]) {
        const listed = new Set<string>();
        let cursor: string | null = null;
        do {
          const page: { cursor: string | null; rows: Record<string, unknown>[] } =
            await r.rows.read(table, cursor);
          for (const row of page.rows) listed.add(String(row["localId"] ?? row["jobId"]));
          cursor = page.cursor;
        } while (cursor !== null);
        expect(listed.size).toBe(rows);
      }
      await store.close();
      return { read };
    },
  );
}, 120_000);

/**
 * Every row of a system table, paged from the start: each page, and every row in turn. Each page
 * reads the store until it holds one row past what it returns, and never again after that.
 */
async function paged(
  { r, store }: Awaited<ReturnType<typeof runner>>,
  table: string,
  key: (row: Record<string, unknown>) => string,
) {
  const calls: number[] = [];
  const ids = store.id.page.read.bind(store.id.page);
  const jobs = store.schedule.read.bind(store.schedule);
  const uploads = store.upload.read.bind(store.upload);
  const spies = [
    vi.spyOn(store.id.page, "read").mockImplementation(async (...args) => {
      const rows = await ids(...args);
      calls.push(rows.length);
      return rows;
    }),
    vi.spyOn(store.schedule, "read").mockImplementation(async (...args) => {
      const rows = await jobs(...args);
      calls.push(rows.length);
      return rows;
    }),
    vi.spyOn(store.upload, "read").mockImplementation(async (...args) => {
      const rows = await uploads(...args);
      calls.push(rows.length);
      return rows;
    }),
  ];
  const pages: string[][] = [];
  let cursor: string | null = null;
  do {
    calls.length = 0;
    const page: { cursor: string | null; rows: Record<string, unknown>[] } = await r.rows.read(
      table,
      cursor,
    );
    let held = 0;
    for (const [at, rows] of calls.entries()) {
      expect(held, "a read after the page held one row past it").toBeLessThanOrEqual(100);
      held += rows;
      if (at === calls.length - 1) expect(held).toBeLessThanOrEqual(101);
    }
    pages.push(page.rows.map(key));
    cursor = page.cursor;
  } while (cursor !== null);
  for (const spy of spies) spy.mockRestore();
  return pages;
}

const sorted = (ids: Iterable<string>) => [...ids].toSorted((a, b) => (a < b ? -1 : a > b ? 1 : 0));

/**
 * Every system table pages its rows in its store key order, each page full but the last, every
 * row once: mappings table by table in schema order then files, and files merged from the ids
 * the device maps and still uploads, each listed once while its metadata stands.
 */
test("every system table pages its rows in key order, each page full but the last", async () => {
  await hegel.testAsync(async (tc) => {
    const count = () => tc.draw(gs.sampledFrom([0, 1, 99, 100, 101, 150]));
    const held = await runner();
    const { r, store } = held;
    const ids = (table: string, rows: number) =>
      Array.from({ length: rows }, (_, at) => localIdForIndex(table, at * 7 + 1));
    const mapped = { notes: ids("notes", count()), tasks: ids("tasks", count()) };
    for (const [table, localIds] of Object.entries(mapped))
      for (const localId of localIds)
        await store.id.write({ table, localId, mapping: "local", createdTime: 1, updatedTime: 1 });
    // Ids the device maps with no file standing, among the files it stores.
    const loose = ids("_storage", tc.draw(gs.integers({ minValue: 0, maxValue: 120 })));
    for (const localId of loose)
      await store.id.write({
        table: "_storage",
        localId,
        mapping: "local",
        createdTime: 1,
        updatedTime: 1,
      });
    const stored: string[] = [];
    for (let at = tc.draw(gs.integers({ minValue: 0, maxValue: 110 })); at > 0; at -= 1)
      stored.push(text(await r.action("notes:store", { text: `f${at}` })));
    // A file deleted while its upload is held: its upload stays, its metadata does not.
    const dropped = stored.splice(0, tc.draw(gs.integers({ minValue: 0, maxValue: 3 })));
    for (const id of dropped) await r.action("notes:drop", { id });
    const jobs = count();
    for (let at = 0; at < jobs; at += 1)
      await store.schedule.write({
        jobId: `job${String(at).padStart(6, "0")}`,
        kind: "mutation",
        name: "notes:add",
        args: {},
        dueTime: at + 1,
        state: "pending",
        createdTime: at + 1,
        updatedTime: at + 1,
      });
    const expect_ = (pages: string[][], rows: readonly string[], full = true) => {
      expect(pages.flat()).toEqual(rows);
      // A page is handed on only while rows follow it: no page but a lone one is empty.
      if (rows.length > 0) expect(pages.at(-1)?.length ?? 0).toBeGreaterThan(0);
      if (full) for (const page of pages.slice(0, -1)) expect(page).toHaveLength(100);
      expect(pages.at(-1)?.length ?? 0).toBeLessThanOrEqual(100);
    };
    expect_(
      await paged(
        held,
        "_id_mappings",
        (row) => `${String(row["table"])}/${String(row["localId"])}`,
      ),
      [
        ...sorted(mapped.notes).map((id) => `notes/${id}`),
        ...sorted(mapped.tasks).map((id) => `tasks/${id}`),
        ...sorted([...loose, ...stored, ...dropped]).map((id) => `_storage/${id}`),
      ],
    );
    expect_(
      await paged(held, "_scheduled_jobs", (row) => String(row["jobId"])),
      Array.from({ length: jobs }, (_, at) => `job${String(at).padStart(6, "0")}`),
    );
    expect_(
      await paged(held, "_pending_uploads", (row) => String(row["localStorageId"])),
      sorted([...stored, ...dropped]),
    );
    // A page of files skips the ids whose file no longer stands, so it may hold fewer.
    expect_(
      await paged(held, "_storage", (row) => String(row["storageId"])),
      sorted(stored),
      false,
    );
    // A cursor that names no position, or a table the device does not hold, reads from the start.
    for (const cursor of ["nowhere", JSON.stringify(["tasks", 5]), JSON.stringify(["gone", "x"])])
      expect(await r.rows.read("_id_mappings", cursor)).toEqual(
        await r.rows.read("_id_mappings", null),
      );
    await store.close();
  }, settings(40));
}, 600_000);
