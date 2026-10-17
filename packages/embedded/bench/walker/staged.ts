/**
 * The quadratics audit's eighth and ninth items, held: a query inside a mutation that has staged
 * `count` rows over one table hands the store's executor as many staged rows, and as many stored
 * rows they stand in for, as it takes, never every row the mutation staged. The query runs over a
 * store that holds no row of its own and counts what each plan call is handed.
 */
import type { GenericDataModel } from "convex/server";

import { Journal } from "../../src/runtime/journal";
import { Overlay } from "../../src/runtime/overlay";
import { Query, type QueryStore } from "../../src/runtime/query";
import type { PlanRead, PlanSpec, StoredDoc, TableDef } from "../../src/storage/types";

/** What the mutation staged: rows it inserted, or stored rows it patched. */
type Shape = "inserts" | "patches";

const TABLE: TableDef = {
  name: "items",
  placement: "device",
  columns: [],
  indexes: [{ name: "by_key", fields: ["key"] }],
};

export class StagedCost {
  /**
   * The staged rows and shadowed ids one query hands the executor after `count` writes: the last
   * row by position after inserts (`order("desc").first()`), or one key's row after patches
   * (`withIndex("by_key", eq).first()`).
   */
  static async run(shape: Shape, count: number): Promise<number> {
    const staged = new Map<string, StoredDoc>();
    const stored = new Map<string, StoredDoc>();
    const overlay = new Overlay(
      TABLE.name,
      {
        row: (_table, id) => staged.get(id),
        bases: (_table, ids) => ids.map((id) => stored.get(id)),
      },
      new Journal(),
    );
    for (let at = 0; at < count; at++) {
      const row = { _id: `items|${at}`, _creationTime: at, key: at };
      if (shape === "patches") stored.set(row._id, row);
      else overlay.insert(row._id);
      staged.set(row._id, { ...row, value: 1 });
      overlay.write(row._id);
    }
    let handed = 0;
    const plan = {
      read: async (spec: PlanSpec): Promise<PlanRead> => {
        handed += spec.staged.length + spec.shadowed.length;
        return {
          docs: [],
          order: spec.staged.map((_, at) => at + 1),
          staged: spec.staged.length,
          read: 0,
          bytes: 0,
          scanned: 0,
          exhausted: true,
          cut: false,
          disclosed: [],
        };
      },
    };
    const refused = (): never => {
      throw new Error("staged cost: only a plan is read");
    };
    const store: QueryStore = {
      doc: {
        page: { read: refused },
        count: { read: refused },
        search: { read: refused, rows: { read: refused } },
        filter: { read: refused },
        read: () => [],
        plan,
      },
    };
    const query = new Query<GenericDataModel, string>(store, TABLE, () => overlay);
    if (shape === "inserts") await query.order("desc").first();
    else await query.withIndex("by_key", (q) => q.eq("key", Math.floor(count / 2))).first();
    return handed;
  }
}
