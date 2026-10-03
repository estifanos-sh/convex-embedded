import * as hegel from "@hegeldev/hegel";
import type { FieldValue } from "../../src/merge/binding";
import { Plan } from "../../src/merge/plan";
import { commitTsPlaceholder } from "../../src/runtime/value";

import { temporaryPath as tmp } from "../testkit/runtime";

import { describe, expect, test } from "vitest";

import { FieldEngine } from "../../src/component/merge/engine";
import { Frame } from "../../src/merge/frame";
import {
  PENDING_COMMIT_TS,
  type DocWrite,
  type ResultEntry,
  type StoreSchema,
} from "../../src/storage/types";
import { getTimerTime } from "../../src/lib/time";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import type { Page } from "../../src/storage/call";
import { adapter, nativeModule, openNativeStore, land } from "../testkit/native";
import { rowPage } from "../testkit/rows";

import { ACTOR, frame, operationId } from "../testkit/merge/requirement";
import { delivery, FORGERIES, forge, history, settings } from "../testkit/merge/history";
import * as gs from "@hegeldev/hegel/generators";
import {
  code as refusalCode,
  hostedPaths,
  type Outcome,
  type Path,
} from "../testkit/merge/verdict";
import { ClockTrie } from "../../src/merge/clock";
import { hex, unhex } from "../../src/merge/identity";
import { ADMISSION_CODES } from "../../src/merge/refusal";
import { Carrier, finalLineage } from "../testkit/merge/lineage";
import type { MergeValue } from "../../src/merge/value";
import { at, bytes, fields, forged, last } from "../testkit/value";

const schema: StoreSchema = {
  hash: "0".repeat(64),
  tables: [
    {
      name: "issues",
      placement: "replicated",
      columns: [{ name: "status" }],
      indexes: [{ name: "by_status", fields: ["status"] }],
    },
  ],
};

const rootSchema: StoreSchema = {
  hash: "3".repeat(64),
  tables: [
    {
      name: "roots",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [
        { field: "doc", kind: "doc", projection: { type: "object", value: {} } },
        { field: "text", kind: "text" },
        { field: "count", kind: "count" },
        { field: "set", kind: "set", member: { type: "string" } },
        { field: "bag", kind: "set", member: { type: "any" } },
      ],
    },
  ],
};

const aliasSchema: StoreSchema = {
  hash: "1".repeat(64),
  tables: [
    {
      name: "users",
      placement: "replicated",
      columns: [{ name: "idx_profile_email", field: "profile.email" }],
      indexes: [
        {
          name: "by_email",
          fields: ["profile.email", "_creationTime"],
          columns: ["idx_profile_email", "creation_time_ms"],
        },
        { name: "by_creation_time", fields: ["_creationTime"], columns: ["creation_time_ms"] },
        { name: "by_id", fields: ["_id"], columns: ["id"] },
      ],
    },
  ],
};

const cacheSchema: StoreSchema = {
  hash: "2".repeat(64),
  tables: [
    {
      name: "issues",
      placement: "replicated",
      columns: [{ name: "status" }],
      indexes: [{ name: "by_status", fields: ["status"] }],
    },
    {
      name: "notes",
      placement: "replicated",
      columns: [{ name: "kind" }],
      indexes: [{ name: "by_kind", fields: ["kind"] }],
    },
    {
      name: "ranked",
      placement: "replicated",
      columns: [{ name: "rank" }],
      indexes: [{ name: "by_rank", fields: ["rank"] }],
    },
  ],
};

async function open(path: string): Promise<Store<NativeStore>> {
  return openNativeStore(nativeModule().Store, path);
}

function issue(id: string, title: string, status: string): DocWrite {
  return {
    table: "issues",
    id,
    data: { title, status },
    cols: { status },
    creationTime: getTimerTime(),
  };
}

function ranked(id: string, rank: number, creationTime = rank): DocWrite {
  return {
    table: "ranked",
    id,
    data: { label: `r${rank}`, rank },
    cols: { rank },
    creationTime,
  };
}

const rankSpec = {
  table: "ranked",
  index: "by_rank",
  order: "asc" as const,
  pageSize: 2,
};

async function openRankedCache(path: string): Promise<Store<NativeStore>> {
  const store = await open(tmp(path));
  await store.setup(cacheSchema);
  await store.commit({
    deletes: [],
    docWrites: [ranked("r1", 1), ranked("r2", 2), ranked("r3", 3), ranked("r4", 4)],
  });
  return store;
}

async function commitRoot(
  store: Store<NativeStore>,
  rowId: string,
  convexId: string,
): Promise<void> {
  await store.commit({
    deletes: [],
    docWrites: [
      {
        table: "roots",
        id: rowId,
        data: { bag: [], count: 0, doc: {}, set: [], text: "" },
        cols: {},
        creationTime: 1,
      },
    ],
    freshIds: [{ table: "roots", id: rowId }],
    idMappings: [
      {
        table: "roots",
        localId: rowId,
        convexId,
        mapping: "mapped",
        createdTime: 1,
        updatedTime: 1,
      },
    ],
  });
}

describe("native storage details", () => {
  test("a native field refuses a self-republishing insert and keeps reading", async () => {
    const store = await open(tmp("native_inert_cycle.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000009";
    await commitRoot(store, rowId, "roots:inert");
    const lineage = await finalLineage("roots", "roots:inert", "doc");
    const carrier = new Carrier();
    const merge = async (update: Uint8Array) => {
      land(
        store,
        { table: "roots", rowId: rowId, field: "doc" },
        "doc",
        carrier.update(update, lineage).buffer,
      );
    };
    const list = operationId(ACTOR, 0n, 0);
    const reference = { kind: "container", operationId: list } as const;
    await merge(
      frame(
        ACTOR,
        0n,
        [],
        [
          { type: "containerCreate", kind: 4 },
          {
            type: "mapAssign",
            address: null,
            key: new TextEncoder().encode("list"),
            value: reference,
          },
        ],
      ).bytes,
    );
    await expect(
      merge(
        frame(
          ACTOR,
          1n,
          [{ actor: ACTOR, counter: 0n, height: 1n }],
          [{ type: "sequenceInsert", address: list, after: null, value: reference }],
        ).bytes,
      ),
    ).rejects.toSatisfy((error) => refusalCode(error) === "ownerNotUnique");
    expect(await store.merge.value.read({ table: "roots", rowId, field: "doc" })).toEqual({
      list: [],
    });
    await store.close();
  });

  // Waits on main 663bd0a1 (scalar selections spelled as runs) landing in the plan and binding.

  // The native executor once returned a group's result still encoded; a result is decoded like a
  // read's, so the binding splices what a group wrote in from it without reading the text back.

  test("binds fresh params per call instead of reusing the cached plan", async () => {
    const store = await open(tmp("native_cache.db"));
    await store.setup(schema);
    await store.commit({
      docWrites: [issue("a", "A", "open"), issue("b", "B", "closed")],
      deletes: [],
    });
    const byStatus = (value: string) =>
      store.doc.page.read({
        table: "issues",
        index: "by_status",
        bounds: [{ kind: "eq", value }],
        order: "asc",
      });
    expect((await byStatus("open")).docs.map((doc) => doc._id)).toEqual(["a"]);
    expect((await byStatus("closed")).docs.map((doc) => doc._id)).toEqual(["b"]);
    await store.close();
  });

  test("native schedule writes reject running jobs without a lease", async () => {
    const store = await open(tmp("native_schedule_exact_state.db"));
    await store.setup(schema);
    await expect(
      store.schedule.write(
        forged({
          jobId: "_scheduled_functions|local",
          kind: "mutation",
          name: "tasks:run",
          args: {},
          dueTime: 1,
          state: "running",
          createdTime: 1,
          updatedTime: 1,
        }),
      ),
    ).rejects.toThrow("invalid scheduled job state: running");
    await store.close();
  });

  test("native commits reject partial terminal metadata", async () => {
    const store = await open(tmp("native_commit_exact_metadata.db"));
    await store.setup(schema);
    await expect(
      store.commit(
        { deletes: [], docWrites: [] },
        forged({
          changes: "omit",
          mutation: "terminal",
          mutationArgs: "{}",
          mutationIsFresh: false,
          mutationId: "mutation:partial",
          mutationName: "issues:send",
          mutationResult: "null",
          push: { json: "{}" },
          source: "local",
        }),
      ),
    ).rejects.toThrow("invalid exact commit metadata");
    await store.close();
  });

  test("plans Convex field paths through storage column aliases", async () => {
    const store = await open(tmp("native_aliases.db"));
    await store.setup(aliasSchema);
    const first = store.clock.read();
    await store.commit({
      docWrites: [
        {
          table: "users",
          id: "users|a",
          data: { profile: { email: "a@example.com" } },
          cols: { idx_profile_email: "a@example.com" },
          creationTime: first,
        },
        {
          table: "users",
          id: "users|b",
          data: { profile: { email: "b@example.com" } },
          cols: { idx_profile_email: "b@example.com" },
          creationTime: store.clock.read(),
        },
      ],
      deletes: [],
    });

    expect(
      (
        await store.doc.page.read({
          table: "users",
          index: "by_email",
          bounds: [{ kind: "eq", value: "b@example.com" }],
          order: "asc",
        })
      ).docs.map((doc) => doc._id),
    ).toEqual(["users|b"]);
    expect(
      (
        await store.doc.page.read({
          table: "users",
          index: "by_creation_time",
          bounds: [{ kind: "range", lower: first, lowerInclusive: true }],
          order: "asc",
        })
      ).docs.map((doc) => doc._id),
    ).toEqual(["users|a", "users|b"]);
    expect(
      (
        await store.doc.page.read({
          table: "users",
          index: "by_id",
          bounds: [{ kind: "eq", value: "users|a" }],
          order: "asc",
        })
      ).docs.map((doc) => doc._id),
    ).toEqual(["users|a"]);
    await store.close();
  });

  test("resumes a scan strictly after an explicit key tuple", async () => {
    const store = await open(tmp("native_resume_key.db"));
    await store.setup(schema);
    await store.commit({
      docWrites: [issue("a", "A", "open"), issue("b", "B", "open"), issue("c", "C", "open")],
      deletes: [],
    });
    const first = await store.doc.page.read({ table: "issues", order: "asc", pageSize: 2 });
    expect(first.cursor).not.toBeNull();
    const boundary = last(first.docs);
    const resumed = await store.doc.page.read({
      table: "issues",
      order: "asc",
      resumeAfterKey: [boundary._creationTime, boundary._id],
    });
    expect(resumed.docs.map((doc) => doc._id)).toEqual(["c"]);

    await expect(
      store.doc.page.read({ table: "issues", order: "desc", cursor: first.cursor! }),
    ).rejects.toThrow("cursor");
    await store.close();
  });

  test("rejects more bounds than the index has columns", async () => {
    const store = await open(tmp("native_too_many_bounds.db"));
    await store.setup(schema);

    await expect(
      store.doc.page.read({
        table: "issues",
        index: "by_status",
        bounds: [
          { kind: "eq", value: "open" },
          { kind: "eq", value: 1 },
          { kind: "eq", value: 2 },
        ],
        order: "asc",
      }),
    ).rejects.toThrow(/more bounds than indexed columns/);
    await store.close();
  });

  test("rejects bounds for unknown tables and indexes", async () => {
    const store = await open(tmp("native_unknown_bound_schema.db"));
    await store.setup(schema);

    await expect(
      store.doc.page.read({
        table: "missing",
        index: "by_status",
        bounds: [{ kind: "eq", value: "open" }],
        order: "asc",
      }),
    ).rejects.toThrow(/missing/);

    await expect(
      store.doc.count.read({
        table: "issues",
        index: "missing",
        bounds: [{ kind: "eq", value: "open" }],
      }),
    ).rejects.toThrow(/unknown index/);

    await store.close();
  });

  test("shares immutable cached docs and invalidates precise cache entries", async () => {
    const store = await open(tmp("native_read_cache_epoch.db"));
    await store.setup(cacheSchema);
    await store.commit({ docWrites: [issue("a", "A", "open")], deletes: [] });

    const first = await store.doc.read("issues", "a");
    expect(first).toBeDefined();
    const second = await store.doc.read("issues", "a");
    expect(second).toBe(first);
    expect(Object.isFrozen(first)).toBe(true);
    expect(() => {
      fields(first).status = "mutated";
    }).toThrow(TypeError);

    await store.commit({
      docWrites: [
        {
          table: "notes",
          id: "n",
          data: { kind: "memo" },
          cols: { kind: "memo" },
          creationTime: getTimerTime(),
        },
      ],
      deletes: [],
    });
    expect(await store.doc.read("issues", "a")).toBe(first);

    await store.commit({ docWrites: [issue("a", "A2", "closed")], deletes: [] });
    const changed = await store.doc.read("issues", "a");
    expect(changed).not.toBe(first);
    expect(changed?.status).toBe("closed");

    const page = await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: "closed" }],
      order: "asc",
    });
    const cachedPage = await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: "closed" }],
      order: "asc",
    });
    expect(cachedPage).toBe(page);
    expect(cachedPage.docs[0]).toBe(page.docs[0]);
    expect(Object.isFrozen(cachedPage)).toBe(true);
    expect(Object.isFrozen(cachedPage.docs[0])).toBe(true);

    await store.commit({
      docWrites: [issue("a", "A3", "closed")],
      deletes: [],
      dataOnlyIds: [{ table: "issues", id: "a" }],
    });
    const closedSpec = {
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq" as const, value: "closed" }],
      order: "asc" as const,
    };
    const dataOnlyPage = await store.doc.page.read(closedSpec);
    expect(dataOnlyPage).not.toBe(page);
    expect(dataOnlyPage.docs[0]?.title).toBe("A3");
    expect(await store.doc.page.read(closedSpec)).toBe(dataOnlyPage);

    await store.commit({ docWrites: [issue("b", "B", "closed")], deletes: [] });
    const invalidatedPage = await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: "closed" }],
      order: "asc",
    });
    expect(invalidatedPage).not.toBe(page);

    await store.close();
  });

  test("refuses to cache a page whose read raced the commit that invalidated it", async () => {
    let releasePage: ((page: Page) => void) | undefined;
    let pageReads = 0;
    const store = adapter({
      clear: async () => undefined,
      clock: () => ({ read: () => 1 }),
      close: async () => undefined,
      commit: async () => ({
        changedTables: ["issues"],
        changes: [],
        commitSeq: 1,
        maintenance: 0,
        mergeOps: [],
      }),
      doc: () => ({
        pageRead: async () => {
          pageReads += 1;
          return await new Promise<Page>((resolve) => {
            releasePage = resolve;
          });
        },
      }),
      setup: async () => undefined,
    });

    const spec = {
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq" as const, value: "open" }],
      order: "asc" as const,
    };
    const racing = store.doc.page.read(spec);
    // Reads cross into the binding batched, once the turn that issued them ends.
    await Promise.resolve();
    await store.commit({ docWrites: [issue("a", "A", "open")], deletes: [] });
    releasePage!(rowPage([{ _id: "a", _creationTime: 1, status: "open", title: "stale" }]));
    expect((await racing).docs[0]?.title).toBe("stale");

    const settled = store.doc.page.read(spec);
    // Reads cross into the binding batched, once the turn that issued them ends.
    await Promise.resolve();
    releasePage!(rowPage([{ _id: "a", _creationTime: 1, status: "open", title: "fresh" }]));
    expect(pageReads).toBe(2);
    expect((await settled).docs[0]?.title).toBe("fresh");

    await store.close();
  });

  test("serves a cached page across a commit that inserts past its end", async () => {
    const store = await openRankedCache("native_read_cache_retain_after.db");

    const page = await store.doc.page.read(rankSpec);
    expect(page.docs.map((doc) => doc.rank)).toEqual([1, 2]);
    expect(page.cursor).not.toBeNull();

    await store.commit({
      deletes: [],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    const served = await store.doc.page.read(rankSpec);

    expect(served).toBe(page);

    await store.close();
  });

  test("invalidates a page an inserted row lands inside", async () => {
    const store = await openRankedCache("native_read_cache_retain_inside.db");
    const page = await store.doc.page.read(rankSpec);

    await store.commit({
      deletes: [],
      docWrites: [ranked("r0", 0, 9)],
      freshIds: [{ table: "ranked", id: "r0" }],
    });
    const reread = await store.doc.page.read(rankSpec);

    expect(reread).not.toBe(page);
    expect(reread.docs.map((doc) => doc.rank)).toEqual([0, 1]);

    await store.close();
  });

  test("invalidates a page whose scan ended exactly at its own boundary", async () => {
    const store = await open(tmp("native_read_cache_retain_exhausted.db"));
    await store.setup(cacheSchema);
    await store.commit({ deletes: [], docWrites: [ranked("r1", 1), ranked("r2", 2)] });

    const page = await store.doc.page.read(rankSpec);
    expect(page.docs.map((doc) => doc.rank)).toEqual([1, 2]);
    expect(page.cursor).toBeNull();

    await store.commit({
      deletes: [],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    const reread = await store.doc.page.read(rankSpec);

    // The rows are unchanged; the cursor is not, and serving the cached `null` would tell the
    // query layer the scan is over and drop the row that follows it.
    expect(reread.docs.map((doc) => doc.rank)).toEqual([1, 2]);
    expect(reread.cursor).not.toBeNull();

    await store.close();
  });

  test("serves a short page whose bounds exclude the inserted row", async () => {
    const store = await open(tmp("native_read_cache_retain_bounds.db"));
    await store.setup(cacheSchema);
    await store.commit({ deletes: [], docWrites: [issue("a", "A", "open")] });

    const spec = {
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq" as const, value: "open" }],
      order: "asc" as const,
      pageSize: 4,
    };
    const page = await store.doc.page.read(spec);
    expect(page.docs).toHaveLength(1);
    expect(page.cursor).toBeNull();

    await store.commit({
      deletes: [],
      docWrites: [issue("b", "B", "closed")],
      freshIds: [{ table: "issues", id: "b" }],
    });
    const served = await store.doc.page.read(spec);

    expect(served).toBe(page);

    await store.close();
  });

  test("invalidates a short page an in-bounds insert would extend", async () => {
    const store = await open(tmp("native_read_cache_retain_short.db"));
    await store.setup(cacheSchema);
    await store.commit({ deletes: [], docWrites: [issue("a", "A", "open")] });

    const spec = {
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq" as const, value: "open" }],
      order: "asc" as const,
      pageSize: 4,
    };
    const page = await store.doc.page.read(spec);

    await store.commit({
      deletes: [],
      docWrites: [issue("b", "B", "open")],
      freshIds: [{ table: "issues", id: "b" }],
    });
    const reread = await store.doc.page.read(spec);

    expect(reread).not.toBe(page);
    expect(reread.docs.map((doc) => doc._id)).toEqual(["a", "b"]);

    await store.close();
  });

  test("serves a descending page across an insert that sorts below it", async () => {
    const store = await openRankedCache("native_read_cache_retain_desc.db");

    const spec = { ...rankSpec, order: "desc" as const };
    const page = await store.doc.page.read(spec);
    expect(page.docs.map((doc) => doc.rank)).toEqual([4, 3]);

    await store.commit({
      deletes: [],
      docWrites: [ranked("r0", 0, 9)],
      freshIds: [{ table: "ranked", id: "r0" }],
    });
    const served = await store.doc.page.read(spec);

    expect(served).toBe(page);

    await store.close();
  });

  test("invalidates a descending page an insert sorts to the head of", async () => {
    const store = await openRankedCache("native_read_cache_retain_desc_head.db");

    const spec = { ...rankSpec, order: "desc" as const };
    const page = await store.doc.page.read(spec);

    await store.commit({
      deletes: [],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    const reread = await store.doc.page.read(spec);

    expect(reread).not.toBe(page);
    expect(reread.docs.map((doc) => doc.rank)).toEqual([9, 4]);

    await store.close();
  });

  test("invalidates a page when an order key moves across its boundary either way", async () => {
    const store = await openRankedCache("native_read_cache_retain_moved.db");

    const outward = await store.doc.page.read(rankSpec);
    expect(outward.docs.map((doc) => doc._id)).toEqual(["r1", "r2"]);
    await store.commit({ deletes: [], docWrites: [{ ...ranked("r2", 9, 2) }] });
    const afterOutward = await store.doc.page.read(rankSpec);
    expect(afterOutward).not.toBe(outward);
    expect(afterOutward.docs.map((doc) => doc._id)).toEqual(["r1", "r3"]);

    await store.commit({ deletes: [], docWrites: [{ ...ranked("r4", 0, 4) }] });
    const afterInward = await store.doc.page.read(rankSpec);
    expect(afterInward).not.toBe(afterOutward);
    expect(afterInward.docs.map((doc) => doc._id)).toEqual(["r4", "r1"]);

    await store.close();
  });

  test("invalidates a page for a commit that deletes beside its insert", async () => {
    const store = await openRankedCache("native_read_cache_retain_delete.db");
    const page = await store.doc.page.read(rankSpec);

    await store.commit({
      deletes: [{ table: "ranked", id: "r1" }],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    const reread = await store.doc.page.read(rankSpec);

    expect(reread).not.toBe(page);
    expect(reread.docs.map((doc) => doc._id)).toEqual(["r2", "r3"]);

    await store.close();
  });

  test("orders an inserted string key by the store's collation, not by JS string order", async () => {
    const store = await open(tmp("native_read_cache_retain_collation.db"));
    await store.setup(cacheSchema);
    // "\u{10000}" is a surrogate pair, so JS orders it below "\uFFFF" while the store — which
    // compares UTF-8 bytes — orders it above. The inserted row lands inside the page under the
    // store's order and after it under the JS one.
    await store.commit({
      deletes: [],
      docWrites: [issue("a", "A", "\u{10000}"), issue("b", "B", "\u{10001}")],
    });

    const spec = { table: "issues", index: "by_status", order: "asc" as const, pageSize: 1 };
    const page = await store.doc.page.read(spec);
    expect(page.docs.map((doc) => doc.status)).toEqual(["\u{10000}"]);
    expect(page.cursor).not.toBeNull();

    await store.commit({
      deletes: [],
      docWrites: [issue("c", "C", "\uFFFF")],
      freshIds: [{ table: "issues", id: "c" }],
    });
    const reread = await store.doc.page.read(spec);

    expect(reread).not.toBe(page);
    expect(reread.docs.map((doc) => doc.status)).toEqual(["\uFFFF"]);

    await store.close();
  });

  test("refuses to cache a page whose read raced a commit that retained another page", async () => {
    let releasePage: ((page: Page) => void) | undefined;
    let pageReads = 0;
    const firstPage = rowPage([{ _id: "r1", _creationTime: 1, rank: 1, label: "r1" }], {
      versions: {},
      cursor: "c",
    });
    const stalePage = rowPage([{ _id: "r2", _creationTime: 2, rank: 2, label: "stale" }], {
      versions: {},
      cursor: "c",
    });
    const freshPage = rowPage([{ _id: "r2", _creationTime: 2, rank: 2, label: "fresh" }], {
      versions: {},
      cursor: "c",
    });
    const release = (page: Page): void => {
      if (!releasePage) throw new Error("no page read is in flight");
      releasePage(page);
    };
    const store = adapter({
      clear: async () => undefined,
      clock: () => ({ read: () => 1 }),
      close: async () => undefined,
      commit: async () => ({
        changedTables: ["ranked"],
        changes: [],
        commitSeq: 1,
        maintenance: 0,
        mergeOps: [],
      }),
      doc: () => ({
        pageRead: async () => {
          const index = pageReads++;
          if (index === 0) return firstPage;
          return await new Promise<Page>((resolve) => {
            releasePage = resolve;
          });
        },
      }),
      setup: async () => undefined,
    });
    await store.setup(cacheSchema);

    const retained = { ...rankSpec, pageSize: 1 };
    const racing = { ...rankSpec, pageSize: 1, bounds: [{ kind: "eq" as const, value: 2 }] };
    const first = await store.doc.page.read(retained);

    const inflight = store.doc.page.read(racing);
    // Reads cross into the binding batched, once the turn that issued them ends.
    await Promise.resolve();
    await store.commit({
      deletes: [],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    release(stalePage);
    expect((await inflight).docs[0]?.label).toBe("stale");

    // The retained page survived the commit; the answer that raced it did not become an entry.
    expect(await store.doc.page.read(retained)).toBe(first);
    const settled = store.doc.page.read(racing);
    // Reads cross into the binding batched, once the turn that issued them ends.
    await Promise.resolve();
    release(freshPage);
    expect((await settled).docs[0]?.label).toBe("fresh");
    expect(pageReads).toBe(3);

    await store.close();
  });

  test("serves a cached page a churning table can no longer evict", async () => {
    const store = await open(tmp("native_read_cache_eviction.db"));
    await store.setup(cacheSchema);
    await store.commit({ docWrites: [issue("a", "A", "open")], deletes: [] });
    const body = "x".repeat(200_000);
    await store.commit({
      deletes: [],
      docWrites: Array.from({ length: 40 }, (_, index) => ({
        table: "notes",
        id: `bulk-${index}`,
        data: { body, kind: "bulk" },
        cols: { kind: "bulk" },
        creationTime: index + 1,
      })),
    });

    const issueSpec = {
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq" as const, value: "open" }],
      order: "asc" as const,
    };
    const page = await store.doc.page.read(issueSpec);

    for (let round = 0; round < 6; round += 1) {
      await store.doc.page.read({
        table: "notes",
        index: "by_kind",
        bounds: [{ kind: "eq", value: "bulk" }],
        order: "asc",
        pageSize: 40,
      });
      await store.commit({
        deletes: [],
        docWrites: [
          {
            table: "notes",
            id: "churn",
            data: { kind: "memo" },
            cols: { kind: "memo" },
            creationTime: 1,
          },
        ],
      });
    }

    const served = await store.doc.page.read(issueSpec);
    expect(served).toBe(page);

    await store.close();
  });

  test("does not share byte-containing docs with cache readers", async () => {
    const store = await open(tmp("native_read_cache_bytes.db"));
    await store.setup(schema);
    await store.commit({
      docWrites: [
        {
          table: "issues",
          id: "bytes",
          data: { bytes: new Uint8Array([1, 2, 3]).buffer, status: "open" },
          cols: { status: "open" },
          creationTime: getTimerTime(),
        },
      ],
      deletes: [],
    });

    const first = await store.doc.read("issues", "bytes");
    const second = await store.doc.read("issues", "bytes");
    expect(second).not.toBe(first);
    new Uint8Array(bytes(at(first, "bytes")))[0] = 9;
    const third = await store.doc.read("issues", "bytes");
    expect(new Uint8Array(bytes(at(third, "bytes")))).toEqual(new Uint8Array([1, 2, 3]));

    await store.close();
  });

  test("resolves timestamped cache rows before updating primed doc and page caches", async () => {
    const store = await open(tmp("native_read_cache_commit_timestamp.db"));
    await store.setup(cacheSchema);
    await store.commit({ docWrites: [issue("a", "before", "open")], deletes: [] });
    await store.doc.read("issues", "a");
    await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: "open" }],
      order: "asc",
    });

    const committed = await store.commit(
      {
        docWrites: [
          {
            table: "issues",
            id: "a",
            data: { status: commitTsPlaceholder, title: "after" },
            cols: [["status", PENDING_COMMIT_TS]],
            creationTime: 1,
            pendingCommitTs: true,
          },
        ],
        deletes: [],
        pendingCommitTs: true,
      },
      { changes: "include", source: "remote", commitTs: true },
    );
    expect(committed.commitTs).toBeTypeOf("bigint");
    expect(await store.doc.read("issues", "a")).toMatchObject({
      status: committed.commitTs,
      title: "after",
    });
    const page = await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: committed.commitTs }],
      order: "asc",
    });
    expect(page.docs).toMatchObject([{ status: committed.commitTs, title: "after" }]);
    await store.close();
  });

  test("clear empties the retained-result surface with the rest of the scope", async () => {
    const store = await open(tmp("native_clear_results.db"));
    await store.setup(schema);
    await store.result.write(resultEntry("retained-across-clear"));
    expect(await store.result.read("retained-across-clear")).toBeDefined();

    await store.clear();

    expect(await store.result.read("retained-across-clear")).toBeUndefined();
    await store.close();
  });

  test("a closed store refuses a read it had already cached", async () => {
    const store = await open(tmp("native_closed_cached_read.db"));
    await store.setup(cacheSchema);
    await store.commit({ docWrites: [issue("cached", "A", "open")], deletes: [] });
    expect(await store.doc.read("issues", "cached")).toBeDefined();

    await store.close();

    // The control: a row the cache never held reaches the binding and hits its closed guard, so a
    // rejection here is what the cached read must also produce.
    await expect(store.doc.read("issues", "uncached")).rejects.toThrow();
    await expect(store.doc.read("issues", "cached")).rejects.toThrow();
  });
});

function resultEntry(key: string): ResultEntry {
  return {
    key,
    function: "issues:list",
    args: "{}",
    schemaHash: "local",
    moduleHash: "local",
    skeleton: new TextEncoder().encode("[]"),
    paths: new TextEncoder().encode(JSON.stringify({ rows: [], members: [] })),
    skeletonHash: "test",
    clock: 1,
  };
}

/** The canonical lineage of `deviceField(name, kind)`: a row the deployment knows as `roots:name`. */

/**
 * The schema the protocol harness delivers into. Protocol cases judge merge law over arbitrary
 * member values; member schema is the device's and the hosted mutation's check, never the
 * component's, so the bare component the harness compares against would accept what a narrower
 * validator refuses.
 */
const protocolSchema: StoreSchema = {
  ...rootSchema,
  tables: rootSchema.tables.map((table) => ({
    ...table,
    mergeFields: table.mergeFields?.map((field) =>
      field.kind === "set" ? { ...field, member: { type: "any" } } : field,
    ),
  })),
};

type FieldKind = "count" | "doc" | "set" | "text";

/** The canonical lineage of `deviceField(name, kind)`: a row the deployment knows as `roots:name`. */
const deviceLineage = (name: string, kind: FieldKind) =>
  finalLineage("roots", `roots:${name}`, kind);

/** A device field on one fresh row, and the path that merges an update into it as a push does. */
const deviceField = async (name: string, kind: FieldKind) => {
  const store = await open(tmp(`native_protocol_${name}.db`));
  await store.setup(protocolSchema);
  const rowId = "roots|000000000000400080000000000000a1";
  await store.commit({
    deletes: [],
    docWrites: [{ table: "roots", id: rowId, data: {}, cols: {}, creationTime: 1 }],
    freshIds: [{ table: "roots", id: rowId }],
    idMappings: [
      {
        table: "roots",
        localId: rowId,
        convexId: `roots:${name}`,
        mapping: "mapped",
        createdTime: 1,
        updatedTime: 1,
      },
    ],
  });
  const merge = async (update: ArrayBuffer) => {
    land(store, { table: "roots", rowId: rowId, field: kind }, kind, update);
  };
  return { store, merge, rowId };
};

/**
 * Every production frame into the hosted component and the device, with the refusal code each side
 * gave each frame it refused. Frames of `epoch` move to the device row's generation; a frame of
 * another epoch keeps its own, so it stays foreign on both sides.
 */
const deliverEverywhere = async (
  kind: FieldKind,
  groups: readonly string[],
  name: string,
  epoch?: bigint,
) => {
  const device = await deviceField(name, kind);
  const lineage = await deviceLineage(name, kind);
  const hosted = new FieldEngine(0n, lineage);
  const refused: { device: string[]; hosted: string[] } = { device: [], hosted: [] };
  const code = (error: unknown) => /(\w+)$/.exec(String(error))?.[1] ?? String(error);
  // One carrier reads the frames in delivery order, so each root resolves against those before it.
  const carrier = new Carrier((each) => (epoch === undefined || each === epoch ? 0n : each));
  for (const hex of groups) {
    const update = carrier.update(Uint8Array.from(Buffer.from(hex, "hex")), lineage).buffer;
    await device.merge(update.slice(0)).catch((error) => refused.device.push(code(error)));
    try {
      hosted.import(update.slice(0), kind);
    } catch (error) {
      refused.hosted.push(code(error));
    }
  }
  return { ...device, hosted, refused };
};

/**
 * Any drawn history of any field kind, authored once in Rust and delivered in a drawn order,
 * reaches the device store and the hosted component alike: each refuses the same frames with the
 * same code, and the device row reads as the component materializes.
 */
describe("device and component parity", () => {
  test("any drawn history renders alike on the device and the component", async () => {
    let cases = 0;
    await hegel.testAsync(async (tc) => {
      const { kind, frames } = delivery(tc);
      cases += 1;
      const { store, hosted, rowId, refused } = await deliverEverywhere(
        kind,
        frames.map((frame) => Buffer.from(frame).toString("hex")),
        `parity_${cases}`,
      );
      try {
        expect(refused.device, "the device refuses what the component refuses").toEqual(
          refused.hosted,
        );
        const row = (await store.doc.read("roots", rowId)) as Record<string, unknown> | undefined;
        expect(row?.[kind], "device").toEqual(hosted.materialize(kind));
      } finally {
        await store.close();
      }
    }, settings(40));
    expect(cases).toBeGreaterThan(0);
  }, 600_000);
});

/**
 * The device's ingest paths: pull, checkpoint and hydrate admission, which the native artifact
 * reaches through its testkit hook (`CONVEX_EMBEDDED_NATIVE_FEATURES=testkit`).
 */
const devicePaths: readonly Path[] = (["pull", "checkpoint", "hydrate"] as const).map(
  (name): Path => ({
    name: `device ${name}`,
    async run(production) {
      const hook = (
        nativeModule() as unknown as {
          testkitSemanticAttempt?: (
            kind: string,
            path: string,
            accepted: string[],
            attempt: string[],
          ) => string;
        }
      ).testkitSemanticAttempt;
      if (hook === undefined) {
        return "the native artifact has no testkit hooks: build it with CONVEX_EMBEDDED_NATIVE_FEATURES=testkit";
      }
      const outcome = JSON.parse(
        hook(production.field, name, [...production.accepted], [...production.attempt]),
      ) as { error?: string; admission: "admitted" | "refused"; code: string | null } & Outcome;
      if (outcome.error !== undefined) return outcome.error;
      return { ...outcome, code: outcome.code ?? undefined };
    },
  }),
);

/**
 * Any drawn history's authored prefix, then the next authored group or a forgery of it (another
 * field, epoch, counter or actor, a context no clock digests to, a reference no group holds, a replay, a
 * truncation) through every ingest path — the hosted component's structural commit, fold import,
 * checkpoint import and restore, and the device's merge, pull, checkpoint and hydrate. Every path
 * keeps the field readable, a refusal changes nothing and names an admission code, every path
 * refuses or none does, and every path that reads the same envelope names the same code.
 */
describe("ingest verdicts", () => {
  test("every ingest path gives any drawn attempt one verdict", async () => {
    let cases = 0;
    await hegel.testAsync(async (tc) => {
      const { kind, frames } = history(tc);
      if (frames.length === 0) return;
      const split = tc.draw(gs.integers({ minValue: 1, maxValue: frames.length }));
      const forgery = tc.draw(gs.sampledFrom(FORGERIES));
      const byte = tc.draw(gs.integers({ minValue: 0, maxValue: 255 }));
      const accepted = frames.slice(0, split);
      const next = frames[split] ?? frames[frames.length - 1]!;
      const attempt = forge(next, accepted, forgery, byte);
      const production = {
        field: kind,
        accepted: accepted.map((frame) => hex(frame)),
        attempt: [hex(attempt)],
      };
      cases += 1;
      const failures: string[] = [];
      const refusals = new Map<string, string | undefined>();
      for (const path of [...hostedPaths, ...devicePaths]) {
        const outcome = await path.run(production);
        // Drawn requirements need not hold, so a prefix the host refuses at its push is no
        // history to attempt against.
        if (typeof outcome === "string" && outcome.startsWith("accepted prefix refused")) return;
        if (typeof outcome === "string") {
          failures.push(`${path.name}: ${outcome}`);
          continue;
        }
        if (outcome.admission !== "refused") continue;
        refusals.set(path.name, outcome.code);
        if (JSON.stringify(outcome.after) !== JSON.stringify(outcome.before)) {
          failures.push(`${path.name}: refused but the field changed`);
        }
        if (!ADMISSION_CODES.some((known) => known === outcome.code)) {
          failures.push(`${path.name}: refused untyped (${String(outcome.code)})`);
        }
      }
      expect(failures.join("\n"), forgery).toBe("");
      // A checkpoint carries each frame behind its own length, so a cut frame reads there as
      // `declaredLengthMismatch` and as `truncated` alone: codes agree within each envelope.
      const envelope = (name: string) => (name.endsWith("checkpoint") ? "checkpoint" : "update");
      for (const kind of ["checkpoint", "update"]) {
        const codes = new Set(
          [...refusals].filter(([name]) => envelope(name) === kind).map(([, code]) => code),
        );
        expect(codes.size <= 1, `${forgery}: ${JSON.stringify(Object.fromEntries(refusals))}`).toBe(
          true,
        );
      }
      // A requirement is judged where a push lands: the structural commit, and the restore that
      // replays it. The paths that take history the host already admitted do not judge it.
      const pushed = [...refusals].every(
        ([name, code]) => code === "requirementNotHeld" && ["structural", "restore"].includes(name),
      );
      if (refusals.size > 0 && !pushed) {
        expect(
          [...refusals.keys()],
          `${forgery}: only some paths refuse ${JSON.stringify(Object.fromEntries(refusals))}`,
        ).toEqual([...hostedPaths, ...devicePaths].map(({ name }) => name));
      }
    }, settings(24));
    expect(cases).toBeGreaterThan(0);
  }, 600_000);
});

/**
 * The next group of any drawn history, authored for another field, is refused as `foreignField`
 * by every ingest path, though its actor already wrote this field and nothing else about it
 * differs: the group names its field, so no path binds it to the first field it reaches.
 */
describe("field scope", () => {
  test("every ingest path refuses a group authored for another field", async () => {
    let cases = 0;
    await hegel.testAsync(async (tc) => {
      const { kind, frames } = history(tc);
      if (frames.length === 0) return;
      const split = tc.draw(gs.integers({ minValue: 1, maxValue: frames.length }));
      const byte = tc.draw(gs.integers({ minValue: 0, maxValue: 255 }));
      const accepted = frames.slice(0, split);
      const next = frames[split] ?? frames[frames.length - 1]!;
      const production = {
        field: kind,
        accepted: accepted.map((frame) => hex(frame)),
        attempt: [hex(forge(next, accepted, "field", byte))],
      };
      const verdicts: Record<string, string | undefined> = {};
      for (const path of [...hostedPaths, ...devicePaths]) {
        const outcome = await path.run(production);
        if (typeof outcome === "string" && outcome.startsWith("accepted prefix refused")) return;
        verdicts[path.name] =
          typeof outcome === "string"
            ? outcome
            : outcome.admission === "refused"
              ? outcome.code
              : outcome.admission;
      }
      cases += 1;
      expect(verdicts).toEqual(
        Object.fromEntries(
          [...hostedPaths, ...devicePaths].map(({ name }) => [name, "foreignField"]),
        ),
      );
    }, settings(12));
    expect(cases).toBeGreaterThan(0);
  }, 600_000);
});

/**
 * The next group of any drawn history with a container no operation publishes is refused
 * `ownerNotUnique`, and with an operation addressing one of its own non-create operations as its
 * container `referenceKindMismatch`, by every ingest path alike.
 */
describe("references", () => {
  test("every ingest path refuses an unpublished container and a wrong-kind reference", async () => {
    let cases = 0;
    await hegel.testAsync(async (tc) => {
      const { kind, frames } = history(tc);
      // The next authored group, so the forgery is the only fault the attempt carries.
      if (frames.length < 2) return;
      const split = tc.draw(gs.integers({ minValue: 1, maxValue: frames.length - 1 }));
      const forgery = tc.draw(gs.sampledFrom(["unpublished", "kind"] as const));
      const byte = tc.draw(gs.integers({ minValue: 0, maxValue: 255 }));
      const accepted = frames.slice(0, split);
      const next = frames[split]!;
      const production = {
        field: kind,
        accepted: accepted.map((frame) => hex(frame)),
        attempt: [hex(forge(next, accepted, forgery, byte))],
      };
      const verdicts: Record<string, string | undefined> = {};
      for (const path of [...hostedPaths, ...devicePaths]) {
        const outcome = await path.run(production);
        if (typeof outcome === "string" && outcome.startsWith("accepted prefix refused")) return;
        verdicts[path.name] =
          typeof outcome === "string"
            ? outcome
            : outcome.admission === "refused"
              ? outcome.code
              : outcome.admission;
      }
      cases += 1;
      const code = forgery === "unpublished" ? "ownerNotUnique" : "referenceKindMismatch";
      expect(verdicts, forgery).toEqual(
        Object.fromEntries([...hostedPaths, ...devicePaths].map(({ name }) => [name, code])),
      );
    }, settings(16));
    expect(cases).toBeGreaterThan(0);
  }, 600_000);
});

describe("object keys are data", () => {
  // `cell/projection-values` assigns an object whose keys are `__proto__`, `constructor` and
  // `prototype`, and one nesting an object under `__proto__`. Every path must hold them as own
  // data, and no prototype anywhere may change.
  test("prototype-named keys round-trip as own data on the device and the component", async () => {
    const field = "doc";
    const entry = (key: string, value: MergeValue) => ({ key, value });
    const group = new Frame(
      {
        groupId: new Uint8Array(24).fill(0xaa, 0, 16),
        epoch: 0n,
        authorContextRoot: unhex(ClockTrie.EMPTY.root(new Uint8Array(32), 0n).slice(3)),
      },
      [
        {
          type: "mapAssign",
          address: null,
          key: new TextEncoder().encode("root"),
          value: {
            kind: "object",
            entries: [
              entry("__proto__", { kind: "string", value: "data" }),
              entry("constructor", {
                kind: "object",
                entries: [entry("polluted", { kind: "boolean", value: true })],
              }),
              entry("nested", {
                kind: "object",
                entries: [
                  entry("__proto__", {
                    kind: "object",
                    entries: [entry("polluted", { kind: "boolean", value: true })],
                  }),
                ],
              }),
              entry("prototype", { kind: "string", value: "data" }),
            ],
          },
        },
      ],
    );
    const { store, hosted, rowId } = await deliverEverywhere(
      field,
      [Buffer.from(group.bytes).toString("hex")],
      "own_keys",
    );
    const row = (await store.doc.read("roots", rowId)) as Record<string, unknown>;
    for (const value of [row[field], hosted.materialize(field)]) {
      const root = (value as { root: Record<string, unknown> }).root;
      expect(Object.getPrototypeOf(root)).toBe(Object.prototype);
      for (const key of ["__proto__", "constructor", "prototype"]) {
        expect(Object.hasOwn(root, key), key).toBe(true);
      }
      expect(Object.getOwnPropertyDescriptor(root, "__proto__")?.value).toBe("data");
      const nested = root.nested as Record<string, unknown>;
      expect(Object.getPrototypeOf(nested)).toBe(Object.prototype);
      expect(Object.getOwnPropertyDescriptor(nested, "__proto__")?.value).toEqual({
        polluted: true,
      });
    }
    expect(({} as { polluted?: unknown }).polluted).toBeUndefined();
    expect(Object.prototype).not.toHaveProperty("polluted");
    await store.close();
  });

  test("a stored document keeps prototype-named keys through write, reopen and read", async () => {
    const path = tmp("native_own_keys_doc.db");
    const writer = await open(path);
    await writer.setup(cacheSchema);
    const data = JSON.parse(
      '{"title":"t","status":"s","__proto__":{"polluted":true},"constructor":"c","prototype":"p"}',
    ) as Record<string, unknown>;
    await writer.commit({
      docWrites: [{ table: "issues", id: "own", data, cols: {}, creationTime: 1 }],
      deletes: [],
    });
    await writer.close();
    // A fresh store has no write cache: the read decodes the bytes storage kept.
    const store = await open(path);
    await store.setup(cacheSchema);
    const read = (await store.doc.read("issues", "own")) as Record<string, unknown>;
    expect(Object.getPrototypeOf(read)).toBe(Object.prototype);
    expect(Object.getOwnPropertyDescriptor(read, "__proto__")?.value).toEqual({ polluted: true });
    expect(read.constructor).toBe("c");
    expect(read.prototype).toBe("p");
    expect(({} as { polluted?: unknown }).polluted).toBeUndefined();
    await store.close();
  });
});

/**
 * A commit that is refused authors nothing and spends no counter (AGENTS.md, "Counter"): the
 * writer reads as it did, and the field's next group authors at that counter and applies.
 */
describe("a commit that is refused authors nothing", () => {
  const outline: StoreSchema = {
    hash: "b".repeat(64),
    tables: [
      {
        name: "documents",
        placement: "replicated",
        columns: [],
        indexes: [],
        mergeFields: [{ field: "outline", kind: "doc", projection: { type: "object", value: {} } }],
      },
    ],
  };
  const rowId = "documents|00000000000040008000000000000002";
  const at = { table: "documents", rowId, field: "outline" };
  const assigned = (name: string) => {
    const plan = new Plan<"map", FieldValue<unknown>>("map");
    plan.group.map.assign({ target: plan.group.root, key: name, value: name });
    return JSON.stringify(plan.commands(null));
  };

  test("the field's next group still authors and applies", async () => {
    const store = await open(tmp("author_refused.db"));
    await store.setup(outline);
    await store.commit({
      deletes: [],
      docWrites: [
        { table: "documents", id: rowId, data: { outline: {} }, cols: {}, creationTime: 1 },
      ],
      freshIds: [{ table: "documents", id: rowId }],
      idMappings: [
        {
          table: "documents",
          localId: rowId,
          convexId: "documents:refused",
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });
    const before = await store.merge.writer.read(at, "doc");
    await expect(
      store.commit({
        deletes: [],
        docWrites: [{ table: "missing", id: rowId, data: {}, cols: {}, creationTime: 2 }],
        mergeOps: [
          {
            table: at.table,
            id: rowId,
            field: at.field,
            seed: {},
            plan: assigned("refused"),
            group: before.group,
          },
        ],
      }),
    ).rejects.toThrow();
    expect(await store.merge.writer.read(at, "doc")).toEqual(before);
    await store.commit({
      deletes: [],
      docWrites: [],
      mergeOps: [
        {
          table: at.table,
          id: rowId,
          field: at.field,
          seed: {},
          plan: assigned("kept"),
          group: before.group,
        },
      ],
    });
    expect(await store.merge.value.read(at)).toEqual({ kept: "kept" });
    await store.close();
  });
});
