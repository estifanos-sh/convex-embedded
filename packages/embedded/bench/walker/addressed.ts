/**
 * {@link Addressed}: a call's records each reading and patching a row by a bare id over `n` and
 * `10n` tables, every record a capture handed the table numbers its call's earlier records learned;
 * counts the `normalizeId` calls each access makes, the first of its table in the call and after.
 */
import { componentsGeneric } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { Limit } from "../../src/lib/limit";
import { TableNumber } from "../../src/lib/table";
import { Capture } from "../../src/server/capture";
import { Computed } from "../../src/server/computed";
import { Installation } from "../../src/server/installation";
import type { Addressed } from "../../../../docs/spec/mutations/replay.yaml";

const FIRST = 10_001;
const ROWS = 3;
const PASSES = 4;

type Counted = { first: number; firstMost: number; later: number; laterMost: number };

export class AddressCost {
  static async run(tables: number): Promise<{ get: Counted; patch: Counted; reads: number }> {
    const names = Array.from({ length: tables }, (_, at) => `t${at}`);
    const installation = new Installation({
      component: componentsGeneric().embedded as never,
      schema: new Computed(
        defineEmbeddedSchema(
          Object.fromEntries(names.map((name) => [name, replicatedTable({ n: v.number() })])),
        ),
      ),
    });
    const numbers = new Map(names.map((name, at) => [name, FIRST + at]));
    const ids = names.map((_, table) =>
      Array.from({ length: ROWS }, (_, row) =>
        TableNumber.encode(FIRST + table, new Uint8Array(16).fill(row + 1)),
      ),
    );
    let asked = 0;
    let reads = 0;
    const fake = {
      db: {
        normalizeId: (table: string, id: string) => {
          asked += 1;
          const number = numbers.get(table);
          return number !== undefined && TableNumber.decode(id) === number ? id : null;
        },
        get: async (table: string, id: string) => {
          reads += 1;
          return { _id: id, _creationTime: 1, n: numbers.get(table) ?? 0 };
        },
        patch: async () => {},
        system: { normalizeId: () => null, get: async () => null },
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(Limit.METRICS.map((metric) => [metric, { used: 0, remaining: 1e12 }])),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name: "bench:addressed", visibility: "public" }),
      },
      runQuery: async () => null,
    };
    const ctx = fake as never;
    const get: Counted = { first: 0, firstMost: 0, later: 0, laterMost: 0 };
    const patch: Counted = { first: 0, firstMost: 0, later: 0, laterMost: 0 };
    const tally = (counted: Counted, first: boolean, calls: number) => {
      if (first) {
        counted.first += calls;
        counted.firstMost = Math.max(counted.firstMost, calls);
      } else {
        counted.later += calls;
        counted.laterMost = Math.max(counted.laterMost, calls);
      }
    };
    const seen = new Set<number>();
    let handed: { table: string; number: number }[] = [];
    for (let record = 0; record < PASSES * tables; record += 1) {
      const capture = new Capture(ctx, installation, undefined, fake.db as never);
      capture.lineages.hand([], handed);
      const table = (record * 7) % tables;
      const id = ids[table]?.[record % ROWS] ?? "";
      const first = !seen.has(table);
      seen.add(table);
      asked = 0;
      await capture.get(id as never);
      tally(get, first, asked);
      asked = 0;
      await capture.patch(id, { n: record });
      tally(patch, first, asked);
      handed = capture.lineages.numbers;
    }
    const later = (PASSES - 1) * tables;
    for (const counted of [get, patch]) {
      counted.first /= tables;
      counted.later /= later;
    }
    return { get, patch, reads };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const [small, large] = [await AddressCost.run(10), await AddressCost.run(100)];
    const lines = (["get", "patch"] as const).flatMap((access) => {
      const [at, atM] = [small[access], large[access]];
      return [
        `gate ${JSON.stringify({ item: "A1", gate: `bare-id ${access} (TS)`, unit: "normalizeId calls an access after its table's first in a call", n: 10, m: 100, at: at.laterMost, atM: atM.laterMost, mean: [at.later, atM.later], bound: "<= 1", pass: at.laterMost <= 1 && atM.laterMost <= 1 })}`,
        `count ${JSON.stringify({ item: "A2", count: `bare-id ${access} (TS), its table's first access in a call`, unit: "normalizeId calls", n: 10, m: 100, mean: [at.first, atM.first], most: [at.firstMost, atM.firstMost], reads: [small.reads, large.reads] })}`,
      ];
    });
    return {
      lines,
      flat: lines.every((line) => !line.startsWith("gate") || line.includes('"pass":true')),
    };
  }
}
