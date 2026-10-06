import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { Change } from "../../../src/runtime/change";
import { Value } from "../../../src/runtime/value";
import { defineEmbeddedSchema, replicatedTable } from "../../../src/schema/define";
import { e } from "../../../src/schema/values";
import { ReadCache } from "../../../src/storage/cache";
import type { CountSpec, DocPage, ReadSpec, StoredDoc } from "../../../src/storage/types";
import { settings } from "../../testkit/merge/history";
import { embedded } from "../../testkit/schema";

/**
 * The read cache against a model of what it holds. `notes` is in the schema, once adopted, with a
 * merge field and an index on `n`, so a page of it that filled and closed is reached only by a row
 * that can sort into it; `plain` is not, so a page of it has no window and every row written into
 * its table reaches it.
 */

const schema = embedded(
  defineEmbeddedSchema({
    notes: replicatedTable({ body: e.text(), n: v.number() }).index("by_n", ["n"]),
  }),
).runtime;

/** The read cache's byte bound, `READ_CACHE_LIMIT_BYTES`, which no export carries. */
const READ_CACHE_LIMIT_BYTES = 64 * 1024 * 1024;
const TABLES = ["notes", "plain"] as const;
/** A page cost that, held twice beside anything else, crosses the cache's byte bound. */
const LARGE = Math.ceil(READ_CACHE_LIMIT_BYTES / 2);
const IDS = ["x", "y", "z"] as const;
type Kind = "count" | "doc" | "page";

interface Held {
  table: string;
  value: unknown;
  bytes: number;
  shareable: boolean;
  /** For a page: the rows it holds, and whether a written row not among them reaches it. */
  ids: readonly string[];
  reach: (row: StoredDoc) => boolean;
}

const always = (): boolean => true;
/**
 * A string two thirds of the bound wide in bytes, built once and shared by every row holding it,
 * so two documents alone cross the bound.
 */
const WIDE = "w".repeat(READ_CACHE_LIMIT_BYTES / 3);

/** What the cache should hold, in each store's recency order, and how its reads fared. */
class Model {
  readonly held: Record<Kind, Map<string, Held>> = {
    count: new Map(),
    doc: new Map(),
    page: new Map(),
  };
  readonly hits: Record<Kind, number> = { count: 0, doc: 0, page: 0 };
  readonly misses: Record<Kind, number> = { count: 0, doc: 0, page: 0 };

  get bytes(): number {
    let total = 0;
    for (const store of Object.values(this.held))
      for (const entry of store.values()) total += entry.bytes;
    return total;
  }

  write(kind: Kind, key: string, entry: Held): void {
    this.held[kind].delete(key);
    this.held[kind].set(key, entry);
    while (this.bytes > READ_CACHE_LIMIT_BYTES) {
      const store = (["page", "count", "doc"] as const)
        .map((name) => this.held[name])
        .find((held) => held.size > 0);
      const oldest = store?.keys().next().value;
      if (store === undefined || oldest === undefined) return;
      store.delete(oldest);
    }
  }

  read(kind: Kind, key: string): Held | undefined {
    const entry = this.held[kind].get(key);
    if (entry === undefined) {
      this.misses[kind] += 1;
      return undefined;
    }
    this.hits[kind] += 1;
    this.held[kind].delete(key);
    this.held[kind].set(key, entry);
    return entry;
  }

  drop(kind: Kind, keep: (entry: Held) => boolean): void {
    for (const [key, entry] of this.held[kind]) if (!keep(entry)) this.held[kind].delete(key);
  }

  clear(): void {
    for (const store of Object.values(this.held)) store.clear();
  }
}

function doc(table: string, id: string, body: string | undefined, size: number): StoredDoc {
  const row: StoredDoc = { _id: id, _creationTime: 1, n: size, pad: "p".repeat(size) };
  if (table === "notes" && body !== undefined) row["body"] = body;
  if (table === "plain") row["bytes"] = new Uint8Array(size % 3).buffer;
  return row;
}

function change(tc: hegel.TestCase): Change {
  if (tc.draw(gs.booleans())) {
    return Change.wholesale(
      tc.draw(gs.arrays(gs.sampledFrom([...TABLES]), { minSize: 1, maxSize: 2 })),
    );
  }
  const table = tc.draw(gs.sampledFrom([...TABLES]));
  const ids = tc.draw(
    gs.arrays(gs.sampledFrom([...IDS]), { minSize: 1, maxSize: 3, unique: true }),
  );
  const written = ids.filter(() => tc.draw(gs.booleans()));
  return Change.batch({
    docWrites: written.map((id) => {
      const { _id, _creationTime, ...data } = doc(
        table,
        id,
        tc.draw(gs.sampledFrom([undefined, "", "b"])),
        tc.draw(gs.integers({ minValue: 0, maxValue: 8 })),
      );
      return { table, id: _id, data, cols: [], creationTime: _creationTime };
    }),
    deletes: ids.filter((id) => !written.includes(id)).map((id) => ({ table, id })),
  });
}

/** The model's account of an applied change: what a wholesale table or a written row drops. */
function applied(model: Model, applying: Change, adopted: boolean): void {
  for (const table of applying.tables)
    for (const kind of ["count", "doc", "page"] as const) {
      model.drop(kind, (entry) => entry.table !== table);
    }
  for (const [table, rows] of applying.rows) {
    if (applying.tables.has(table)) continue;
    model.drop("count", (entry) => entry.table !== table);
    model.drop(
      "page",
      (entry) =>
        entry.table !== table ||
        [...rows].every(
          ([id, row]) => !entry.ids.includes(id) && (row === undefined || !entry.reach(row)),
        ),
    );
    for (const [id, row] of rows) {
      const key = `${table}\0${id}`;
      if (row === undefined || (adopted && table === "notes" && row["body"] === undefined))
        model.held.doc.delete(key);
      else model.write("doc", key, held(table, row));
    }
  }
}

function held(table: string, value: unknown): Held {
  const { bytes, shareable } = Value.freeze(value);
  return { table, value, bytes, shareable, ids: [], reach: always };
}

/** The value a read or write hands back: the held one when it is shareable, else a copy of it. */
function handed(answer: unknown, entry: Held): void {
  expect(answer).toEqual(entry.value);
  if (typeof entry.value === "object" && entry.value !== null) {
    if (entry.shareable) expect(answer).toBe(entry.value);
    else expect(answer).not.toBe(entry.value);
  }
}

/**
 * Under any drawn reads, writes, races, changes and clears: a read answers exactly what the model
 * holds and counts as a hit or a miss; a write lands unless a change to its table or a clear came
 * between its slot and the write; a change drops what it reaches; and the cache's entries, bytes,
 * hits and misses are the model's after every step.
 */
test("the read cache holds, answers and drops exactly what a model of it does", () => {
  hegel.test((tc) => {
    const cache = new ReadCache();
    const model = new Model();
    let adopted = tc.draw(gs.booleans());
    if (adopted) cache.adoptSchema(schema);
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 30 }));
    for (let step = 0; step < steps; step += 1) {
      const table = tc.draw(gs.sampledFrom([...TABLES]));
      const kind = tc.draw(gs.sampledFrom(["count", "doc", "page"] as const));
      const id = tc.draw(gs.sampledFrom([...IDS]));
      const count: CountSpec = { table, index: tc.draw(gs.sampledFrom([undefined, "by_n"])) };
      const read: ReadSpec = {
        table,
        ...(table === "notes" ? { index: "by_n" } : {}),
        order: tc.draw(gs.sampledFrom(["asc", "desc"] as const)),
        pageSize: tc.draw(gs.sampledFrom([undefined, 1, 2])),
      };
      const key =
        kind === "doc"
          ? cache.docSlot(table, id).key
          : kind === "count"
            ? cache.countSlot(count).key
            : cache.pageSlot(read).key;
      switch (tc.draw(gs.sampledFrom(["read", "write", "apply", "clear"] as const))) {
        case "read": {
          const entry = model.read(kind, key);
          let found: boolean;
          let answer: unknown;
          if (kind === "doc") {
            const lookup = cache.readDoc(cache.docSlot(table, id));
            found = lookup.found;
            answer = lookup.found ? lookup.value : undefined;
          } else if (kind === "count") {
            const lookup = cache.readCount(cache.countSlot(count));
            found = lookup.found;
            answer = lookup.found ? lookup.value : undefined;
          } else {
            answer = cache.readPage(cache.pageSlot(read));
            found = answer !== undefined;
          }
          expect(found).toBe(entry !== undefined);
          if (entry !== undefined) handed(answer, entry);
          break;
        }
        case "write": {
          const slot =
            kind === "doc"
              ? cache.docSlot(table, id)
              : kind === "count"
                ? cache.countSlot(count)
                : cache.pageSlot(read);
          const race = tc.draw(gs.sampledFrom(["none", "change", "clear"] as const));
          let raced = race === "clear";
          if (race === "change") {
            const racing = change(tc);
            raced = racing.tables.has(table) || racing.rows.has(table);
            applied(model, racing, adopted);
            cache.apply(racing);
          }
          if (race === "clear") {
            model.clear();
            cache.clear();
          }
          const size = tc.draw(gs.integers({ minValue: 0, maxValue: 8 }));
          let entry: Held;
          if (kind === "doc") {
            const value = tc.draw(gs.booleans()) ? doc(table, id, "b", size) : undefined;
            entry = held(table, value);
            handed(cache.writeDoc(slot, value), entry);
          } else if (kind === "count") {
            const value = tc.draw(gs.sampledFrom([null, 0, 1, size]));
            entry = held(table, value);
            handed(cache.writeCount(slot, value), entry);
          } else {
            const cost = tc.draw(gs.sampledFrom([undefined, 0, LARGE, 2 * LARGE]));
            const value: DocPage = {
              cursor: tc.draw(gs.sampledFrom([null, "c"])),
              docs: IDS.slice(0, size % 4).map((each) =>
                doc(table, each, "b", tc.draw(gs.integers({ minValue: 0, maxValue: 8 }))),
              ),
              ...(cost === undefined ? {} : { cost }),
            };
            const last = value.docs.at(-1);
            const closed =
              read.pageSize !== undefined &&
              value.docs.length >= read.pageSize &&
              value.cursor !== null;
            const windowed = adopted && table === "notes" && closed && last !== undefined;
            const reach = (row: StoredDoc): boolean => {
              if (!windowed) return true;
              const [at, end] = [Number(row["n"]), Number(last["n"])];
              return read.order === "asc" ? at <= end : at >= end;
            };
            const frozen = held(table, value);
            entry = {
              ...frozen,
              bytes: cost ?? frozen.bytes,
              shareable: cost !== undefined || frozen.shareable,
              ids: value.docs.map((row) => row._id),
              reach,
            };
            handed(cache.writePage(slot, value, read), entry);
          }
          if (!raced) model.write(kind, key, entry);
          break;
        }
        case "apply": {
          const applying = change(tc);
          applied(model, applying, adopted);
          cache.apply(applying);
          break;
        }
        case "clear":
          model.clear();
          if (tc.draw(gs.booleans())) cache.clear();
          else {
            cache.adoptSchema(schema);
            adopted = true;
          }
          break;
      }
      const stats = cache.stats();
      expect(stats.entries).toEqual({
        count: model.held.count.size,
        doc: model.held.doc.size,
        page: model.held.page.size,
      });
      expect(stats.bytes).toBe(model.bytes);
      expect(stats.hits).toEqual(model.hits);
      expect(stats.misses).toEqual(model.misses);
    }
  }, settings(300));
});

/**
 * A page of an indexed table that filled and closed ends at its last row: a row written past that
 * end in the page's order cannot appear in it and leaves it held, and every other row written to
 * the table (at or before the end, or one the page holds) drops it. A page that did not close is
 * dropped by any row written to its table.
 */
test("a closed page is dropped exactly by the rows that can sort into it", () => {
  hegel.test((tc) => {
    const cache = new ReadCache();
    cache.adoptSchema(schema);
    const order = tc.draw(gs.sampledFrom(["asc", "desc"] as const));
    const ns = tc.draw(gs.arrays(gs.integers({ minValue: 0, maxValue: 8 }), { maxSize: 3 }));
    const pageSize = tc.draw(
      gs.sampledFrom([
        undefined,
        Math.max(1, ns.length - 1),
        Math.max(1, ns.length),
        ns.length + 1,
      ]),
    );
    const read: ReadSpec = { table: "notes", index: "by_n", order, pageSize };
    const page: DocPage = {
      cursor: tc.draw(gs.sampledFrom([null, "c"])),
      docs: ns.map((n, at) => doc("notes", IDS[at] ?? "x", "b", n)),
    };
    cache.writePage(cache.pageSlot(read), page, read);
    const id = tc.draw(gs.sampledFrom(["x", "y", "w"]));
    const n = tc.draw(gs.integers({ minValue: 0, maxValue: 8 }));
    const deleted = tc.draw(gs.booleans());
    const { _id, _creationTime, ...data } = doc("notes", id, "b", n);
    cache.apply(
      Change.batch({
        docWrites: deleted
          ? []
          : [{ table: "notes", id: _id, data, cols: [], creationTime: _creationTime }],
        deletes: deleted ? [{ table: "notes", id }] : [],
      }),
    );
    const last = ns.at(-1);
    const closed = pageSize !== undefined && ns.length >= pageSize && page.cursor !== null;
    const holds = page.docs.some((row) => row._id === id);
    const past = last !== undefined && (order === "asc" ? n > last : n < last);
    const kept = !holds && (deleted || (closed && past));
    expect(cache.readPage(cache.pageSlot(read))).toBe(kept ? page : undefined);
  }, settings(300));
});

/**
 * Past the byte bound the cache evicts pages first, then counts, then documents, each store its
 * least recently read or written entry first, until it is within the bound again.
 */
test("the cache evicts least recently used pages, then counts, then documents, past its bound", () => {
  hegel.test((tc) => {
    const cache = new ReadCache();
    const model = new Model();
    const quarter = READ_CACHE_LIMIT_BYTES / 4;
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 24 }));
    for (let step = 0; step < steps; step += 1) {
      const kind = tc.draw(gs.sampledFrom(["count", "doc", "page"] as const));
      const at = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
      const read: ReadSpec = { table: "plain", order: "asc", pageSize: at + 1 };
      const slot =
        kind === "page"
          ? cache.pageSlot(read)
          : kind === "count"
            ? cache.countSlot({ table: "plain", index: `i${at}` })
            : cache.docSlot("plain", `d${at}`);
      if (tc.draw(gs.booleans())) {
        const entry = model.read(kind, slot.key);
        const found =
          kind === "page"
            ? cache.readPage(slot) !== undefined
            : kind === "count"
              ? cache.readCount(slot).found
              : cache.readDoc(slot).found;
        expect(found).toBe(entry !== undefined);
      } else if (kind === "page") {
        const cost = tc.draw(gs.sampledFrom([quarter - 1, quarter, quarter + 1, 2 * quarter]));
        const value: DocPage = { cursor: null, docs: [], cost };
        cache.writePage(slot, value, read);
        model.write(kind, slot.key, { ...held("plain", value), bytes: cost, shareable: true });
      } else if (kind === "count") {
        cache.writeCount(slot, at);
        model.write(kind, slot.key, held("plain", at));
      } else {
        const value: StoredDoc = {
          _id: `d${at}`,
          _creationTime: 1,
          pad: tc.draw(gs.booleans()) ? WIDE : "",
        };
        cache.writeDoc(slot, value);
        model.write(kind, slot.key, held("plain", value));
      }
      const stats = cache.stats();
      expect(stats.bytes).toBe(model.bytes);
      expect(stats.bytes).toBeLessThanOrEqual(READ_CACHE_LIMIT_BYTES);
      expect(stats.entries).toEqual({
        count: model.held.count.size,
        doc: model.held.doc.size,
        page: model.held.page.size,
      });
    }
  }, settings(300));
});

/**
 * A page is reached through the rows it holds now: once a write replaced it in its slot, or a
 * clear dropped it, a row only the earlier page held reaches nothing, so deleting that row leaves
 * the page now in the slot held.
 */
test("a page is reached by the rows it holds, never by those of a page it replaced", () => {
  hegel.test((tc) => {
    const cache = new ReadCache();
    const read: ReadSpec = { table: "plain", order: "asc", pageSize: 2 };
    const first: DocPage = { cursor: null, docs: [doc("plain", "x", undefined, 0)] };
    const second: DocPage = { cursor: null, docs: [doc("plain", "y", undefined, 0)] };
    cache.writePage(cache.pageSlot(read), first, read);
    if (tc.draw(gs.booleans())) cache.clear();
    cache.writePage(cache.pageSlot(read), second, read);
    const gone = tc.draw(gs.sampledFrom(["x", "y"]));
    cache.apply(Change.batch({ docWrites: [], deletes: [{ table: "plain", id: gone }] }));
    expect(cache.readPage(cache.pageSlot(read)) !== undefined).toBe(gone === "x");
  }, settings(40));
});
