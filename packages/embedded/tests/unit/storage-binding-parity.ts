import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import type { NativeBinding } from "../../src/storage/native";
import type { ColValue } from "../../src/storage/types";
import { settings } from "../testkit/merge/history";
import { adapter } from "../testkit/native";
import { at, first } from "../testkit/value";

/**
 * The production adapter spells every drawn column value as the declared `Scalar` union the call
 * table encodes: a bigint exactly, a double as itself with −0, NaN and the infinities intact,
 * `undefined` and `null` as their own variants.
 */
test("every drawn column value reaches the binding in its tagged spelling", async () => {
  await hegel.testAsync(async (tc) => {
    const values: ColValue[] = tc.draw(
      gs.arrays(
        gs.oneOf<ColValue>(
          gs.text({ maxSize: 6 }),
          gs.bigIntegers({ minValue: -(2n ** 63n), maxValue: 2n ** 63n - 1n }),
          gs.floats(),
          gs.sampledFrom<ColValue>([-0, Number.NaN, Infinity, -Infinity]),
          gs.booleans(),
          gs.just<ColValue>(undefined),
          gs.just<ColValue>(null),
        ),
        { minSize: 1, maxSize: 6 },
      ),
    );
    let captured: Parameters<NativeBinding["commit"]>[0] | undefined;
    const binding = adapter({
      clock: () => ({ read: () => 1 }),
      commit: async (batch) => {
        captured = batch;
        return {
          changedTables: [],
          changes: [],
          commitSeq: 1,
          walCheckpointDue: false,
          mergeOps: [],
        };
      },
    });
    await binding.commit({
      docWrites: [
        {
          table: "documents",
          id: "documents:1",
          data: {},
          cols: values.map((value, index): [string, ColValue] => [`c${index}`, value]),
          creationTime: 1,
        },
      ],
      deletes: [],
    });
    const cols = first(captured?.docWrites ?? [], "captured write").cols;
    values.forEach((value, index) => {
      const col: unknown = cols[index];
      const name = `c${index}`;
      switch (typeof value) {
        case "string":
          expect(col).toEqual({ name, value: { kind: "text", value } });
          break;
        case "bigint":
          expect(col).toEqual({ name, value: { kind: "int", value } });
          break;
        case "number":
          expect(at(col, "name")).toBe(name);
          expect(at(col, "value")).toMatchObject({ kind: "real" });
          expect(Object.is(at(at(col, "value"), "value"), value)).toBe(true);
          break;
        case "boolean":
          expect(col).toEqual({ name, value: { kind: "bool", value } });
          break;
        case "undefined":
          expect(col).toEqual({ name, value: { kind: "undefined" } });
          break;
        default:
          expect(col).toEqual({ name, value: { kind: "null" } });
      }
    });
  }, settings(100));
});
