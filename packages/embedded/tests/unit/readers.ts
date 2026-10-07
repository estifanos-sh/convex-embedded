import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { Change } from "../../src/runtime/change";
import { type End, Intervals } from "../../src/runtime/intervals";
import { Readers } from "../../src/runtime/readers";
import { Reads } from "../../src/runtime/reads";
import type { StoredDoc } from "../../src/storage/types";
import { settings } from "../testkit/merge/history";

const TABLE = "items";
const FIELDS = ["n", "_creationTime", "_id"] as const;
const ids = ["a", "b", "c", "d"] as const;
const small = gs.integers({ minValue: 0, maxValue: 6 });

const doc = (id: string, n: number, c: number): StoredDoc => ({
  _id: id,
  _creationTime: 1,
  n,
  c: `c${c}`,
});

function end(tc: hegel.TestCase): End | undefined {
  if (tc.draw(gs.integers({ minValue: 0, maxValue: 3 })) === 0) return undefined;
  return { key: [tc.draw(small)], side: tc.draw(gs.booleans()) ? 1 : -1 };
}

/** One evaluation's read set: some of a table read whole, rows by id, equalities and windows. */
function drawn(tc: hegel.TestCase): Reads {
  const reads = new Reads();
  if (tc.draw(gs.integers({ minValue: 0, maxValue: 5 })) === 0) reads.table(TABLE);
  for (const id of ids) if (tc.draw(gs.booleans())) reads.doc(TABLE, id);
  for (let at = tc.draw(gs.integers({ minValue: 0, maxValue: 2 })); at > 0; at -= 1) {
    const value = `c${tc.draw(small)}`;
    reads.scan(TABLE, (row) => row["c"] === value, { field: "c", value });
  }
  for (let at = tc.draw(gs.integers({ minValue: 0, maxValue: 2 })); at > 0; at -= 1) {
    const interval = { lower: end(tc), upper: end(tc) };
    reads.range(TABLE, "by_n", FIELDS, interval, (row) =>
      Intervals.holds(
        interval,
        FIELDS.map((field) => row[field]),
      ),
    );
  }
  return reads;
}

/** A change writing or deleting drawn rows, or every row of the table. */
function change(tc: hegel.TestCase): Change {
  if (tc.draw(gs.integers({ minValue: 0, maxValue: 7 })) === 0) return Change.wholesale([TABLE]);
  const writes = [];
  const deletes = [];
  for (let at = tc.draw(gs.integers({ minValue: 1, maxValue: 2 })); at > 0; at -= 1) {
    const id = tc.draw(gs.sampledFrom([...ids, "e"]));
    if (tc.draw(gs.booleans())) deletes.push({ table: TABLE, id });
    else {
      const row = doc(id, tc.draw(small), tc.draw(small));
      writes.push({
        table: TABLE,
        id,
        data: { n: row["n"], c: row["c"] },
        cols: [],
        creationTime: row._creationTime,
      });
    }
  }
  return Change.batch({ docWrites: writes, deletes });
}

/**
 * A change reaches exactly the readers whose read set it hits, as each read set judges it,
 * whatever was filed and removed in whatever order, and once every reader leaves nothing is filed.
 */
test("a change reaches exactly the readers whose read set it hits, and readers leave nothing", async () => {
  await hegel.testAsync((tc) => {
    const readers = new Readers<number>();
    const filed = new Map<number, Reads>();
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 30 }));
    for (let step = 0; step < steps; step += 1) {
      const held = [...filed.keys()];
      if (held.length > 0 && tc.draw(gs.integers({ minValue: 0, maxValue: 2 })) === 0) {
        const reader = held[tc.draw(gs.integers({ minValue: 0, maxValue: held.length - 1 }))] ?? 0;
        const reads = filed.get(reader);
        if (reads !== undefined) readers.delete(reader, reads);
        filed.delete(reader);
      } else {
        const reads = drawn(tc);
        readers.add(step, reads);
        filed.set(step, reads);
      }
      const written = change(tc);
      const reached = new Set<number>();
      readers.reach(written, reached);
      const hit = [...filed]
        .filter(([, reads]) => reads.changed(written)?.size !== 0)
        .map(([reader]) => reader);
      expect([...reached].toSorted((a, b) => a - b)).toEqual(hit.toSorted((a, b) => a - b));
    }
    for (const [reader, reads] of filed) readers.delete(reader, reads);
    expect(readers.empty).toBe(true);
  }, settings(200));
});
