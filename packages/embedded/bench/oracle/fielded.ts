/**
 * The growth sweep's items axis for a list and a tree whose items nest a collaborative kind: the
 * kinds the held store keys none of (docs/spec/fields/merge.yaml, Holds), so the field log carries
 * them (`component/sequenced/lists.ts`). One device writes one item at a time over `s` and `10s`
 * items, each record pushed through the component's `push` and folded by its `fold`, as
 * `bench/walker/walked.ts` drives them over a counted store: the index ranges, documents and
 * bytes each read and wrote, per write.
 */
import type { Value } from "convex/values";

import { DocumentSize } from "../../src/lib/size";
import type { Kind } from "../../src/sequence/schema";
import { type Shape, Walked } from "../walker/walked";

/** A collaborative kind an item nests: a count, which a one-item write moves by one. */
const ITEM: Kind = { kind: "map", fields: [["n", { kind: "count" }]] };

export const FIELDED: readonly (readonly [string, Kind])[] = [
  ["list:fields", { kind: "list", item: ITEM }],
  ["tree:fields", { kind: "tree", item: ITEM }],
];

export type Spent = Readonly<Record<"ranges" | "read" | "bytes" | "written" | "wrote", number>>;

const decodeItem = (value: Value): Readonly<Record<string, Value | undefined>> | undefined =>
  typeof value === "object" &&
  value !== null &&
  !Array.isArray(value) &&
  !(value instanceof ArrayBuffer)
    ? Object.fromEntries(Object.entries(value))
    : undefined;

/** The write that keeps the field's size: one drawn item's count moved by one. */
const bumped = (held: Value, at: number): Value => {
  if (!Array.isArray(held)) return held;
  return held.map((item, index) => {
    const object = decodeItem(item);
    if (index !== at % held.length || object === undefined) return item;
    const n = object.n;
    return { ...object, n: (typeof n === "number" ? n : 0) + 1 };
  });
};

export class Fielded {
  constructor(
    private readonly kind: Kind,
    private readonly items: number,
  ) {}

  /** Each write's push and fold counts over `rounds` writes, or the run's mismatches. */
  async run(
    rounds: number,
  ): Promise<{ push: Spent[]; settle: Spent[]; tables: ReadonlyMap<string, number> } | string> {
    const shape: Shape = {
      name: "fielded",
      kind: this.kind,
      seed: Array.from({ length: this.items }, (_, at) => ({ k: `t${at}`, n: 0 })),
      next: (held, draw) => bumped(held, draw(this.items)),
    };
    const walked = await Walked.open(shape);
    let wrote = 0;
    const tables = new Map<string, number>();
    let settling = false;
    const count = (table: string, value: Record<string, unknown>): void => {
      const bytes = DocumentSize.value(value);
      wrote += bytes;
      if (settling) tables.set(table, (tables.get(table) ?? 0) + bytes / rounds);
    };
    const { db } = walked.store;
    const { insert, patch, replace } = db;
    db.insert = async (table, value) => {
      count(table, value);
      return await insert(table, value);
    };
    db.patch = async (table, id, value) => {
      count(table, value);
      await patch(table, id, value);
    };
    db.replace = async (table, id, value) => {
      count(table, value);
      await replace(table, id, value);
    };
    const now = (): Spent => ({
      ranges: walked.store.counted.ranges,
      read: walked.store.counted.documents,
      bytes: walked.store.counted.bytes,
      written: walked.waves.written,
      wrote,
    });
    const spent = async (body: () => Promise<void>): Promise<Spent> => {
      const before = now();
      await body();
      const after = now();
      return {
        ranges: after.ranges - before.ranges,
        read: after.read - before.read,
        bytes: after.bytes - before.bytes,
        written: after.written - before.written,
        wrote: after.wrote - before.wrote,
      };
    };
    const push: Spent[] = [];
    const settle: Spent[] = [];
    for (let round = 0; round < rounds; round += 1) {
      const records = walked.records(1);
      push.push(
        await spent(async () => {
          await walked.push(records);
        }),
      );
      settling = true;
      settle.push(await spent(async () => await walked.fold()));
      settling = false;
    }
    return walked.mismatches.length === 0 ? { push, settle, tables } : walked.mismatches.join("; ");
  }
}
