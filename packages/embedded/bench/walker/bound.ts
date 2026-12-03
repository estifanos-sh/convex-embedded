/**
 * {@link Behind}, {@link Shared}: the lineage work one record of a push call does before its run
 * (`clear`, `find`, `bind`, as `server/push.ts` calls them), after `m` and `10m` earlier records
 * each named an id minted for a row: one the deployment does not hold yet, which `bind` spells
 * hosted and keeps, or one a lookup finds, which `find` keeps. Counts the elements the record's
 * maps and sets touch.
 */
import { componentsGeneric } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { Minted } from "../../src/lib/minted";
import { TableNumber } from "../../src/lib/table";
import { Computed } from "../../src/server/computed";
import { Installation } from "../../src/server/installation";
import { Lineages } from "../../src/server/lineage";
import { Touches } from "./touches";
import type { Behind } from "../../../../docs/spec/storage/ids.md";
import type { Shared } from "../../../../docs/spec/fields/lineage.yaml";

const NUMBER = 10_001;
const LAST = 16;

export class BoundCost {
  static async run(records: number, found: boolean): Promise<number> {
    const installation = new Installation({
      component: componentsGeneric().embedded as never,
      schema: new Computed(
        defineEmbeddedSchema({ notes: replicatedTable({ parent: v.optional(v.string()) }) }),
      ),
    });
    const bits = (at: number): Uint8Array => {
      const out = new Uint8Array(16);
      new DataView(out.buffer).setUint32(0, at + 1);
      return out;
    };
    const minted = Array.from({ length: records + LAST }, (_, at) =>
      Minted.text("notes", bits(at)),
    );
    const hosted = new Map(minted.map((id, at) => [id, TableNumber.encode(NUMBER, bits(at))]));
    const ctx = {
      db: {
        normalizeId: (table: string, id: string) =>
          table === "notes" && TableNumber.decode(id) === NUMBER ? id : null,
        system: { normalizeId: () => null },
      },
      runQuery: async (_: unknown, { rows }: { rows: { lineage: string }[] }) =>
        rows.map(({ lineage }) => (found ? (hosted.get(lineage) ?? null) : null)),
    };
    const lineages = new Lineages(ctx as never, installation);
    lineages.hand([], [{ table: "notes", number: NUMBER }]);
    let touched = 0;
    for (const [at, id] of minted.entries()) {
      const args = { parent: id };
      const touches = at < records ? undefined : new Touches();
      lineages.clear();
      await lineages.find([args, []], "");
      await lineages.bind(args);
      touched += touches?.count ?? 0;
      touches?.close();
    }
    return touched / LAST;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const m = 200;
    const lines: string[] = [];
    let flat = true;
    for (const found of [false, true]) {
      const [at, atM] = [await BoundCost.run(m, found), await BoundCost.run(10 * m, found)];
      const pass = atM <= 2 * Math.max(at, 1);
      flat &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item: "S10", gate: `lineage bind ${found ? "found" : "behind"} (TS)`, unit: "map and set elements one record's clear, find and bind touch after m records' ids", n: m, m: 10 * m, at, atM, ratio: atM / Math.max(at, 1), bound: "<= 2x", pass })}`,
      );
    }
    return { lines, flat };
  }
}
