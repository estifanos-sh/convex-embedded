import { makeFunctionReference } from "convex/server";

import { LIMITS } from "../../src/lib/limits";
import { DocumentSize } from "../../src/lib/size";
import { Slices } from "../../src/server/slices";
import type { Whole } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import { FieldLog } from "./fieldlog";

const flush = makeFunctionReference<"mutation">("joinbytes:flush");
const heads = makeFunctionReference<"query">("joinbytes:heads");
const values = makeFunctionReference<"query">("joinbytes:values");
const leave = makeFunctionReference<"mutation">("joinbytes:leave");

const VALUE = 1_000_000;
const COUNT = 20;
const ROWS = LIMITS.arrayItems;
const FIELDS = 80;

/** {@link Whole} */
export class FieldBytes {
  constructor(private readonly gate: FieldLog) {}

  static sections(gate: FieldLog): readonly (readonly [string, () => Promise<void>])[] {
    const bytes = new FieldBytes(gate);
    return [
      ["bytes read: values past Convex's read limit", () => bytes.read()],
      ["bytes sent: rows of many collaborative fields", () => bytes.sent()],
    ];
  }

  async read(): Promise<void> {
    const { gate } = this;
    const join = String(
      await gate.hosted.mutation(flush, { from: 0, count: COUNT / 2, bytes: VALUE }),
    );
    await gate.hosted.mutation(flush, {
      id: join,
      from: COUNT / 2,
      count: COUNT / 2,
      bytes: VALUE,
    });
    const total = COUNT * VALUE;
    FieldLog.print(`  ${COUNT} values of ${VALUE} bytes: ${total} against ${LIMITS.bytesRead}`);
    try {
      const head = (await gate.hosted.query(heads, { id: join, rows: COUNT })) as {
        heads: number;
        carried: number;
        ids: string[];
      };
      FieldLog.print(`  heads carried ${head.carried} of ${head.heads}, ${head.ids.length} left`);
      gate.check(head.heads === COUNT, `heads named ${head.heads} of ${COUNT}`);
      gate.check(
        head.carried * VALUE <= LIMITS.bytesRead - LIMITS.documentBytes + VALUE,
        `heads carried ${head.carried} values, ${head.carried * VALUE} bytes`,
      );
      let rest = head.ids;
      let calls = 0;
      while (rest.length > 0) {
        const read = Number(await gate.hosted.query(values, { id: join, ids: rest }));
        calls++;
        gate.check(read > 0, "values returned none of the ids it was handed");
        if (read === 0) break;
        rest = rest.slice(read);
      }
      FieldLog.print(`  values read the remainder in ${calls} calls`);
      gate.check(head.carried + head.ids.length === COUNT, "heads dropped a value");
    } catch (error) {
      gate.fail(`a read past the limit threw: ${String(error).slice(0, 300)}`);
    } finally {
      await gate.hosted.mutation(leave, { id: join });
    }
  }

  async sent(): Promise<void> {
    const { gate } = this;
    const rows = Array.from({ length: ROWS }, (_, at) => ({
      table: "notes",
      rowId: `row${String(at).padStart(30, "0")}`,
      held: Array.from({ length: FIELDS }, (_f, field) => ({
        field: `field${field}`,
        stamp: field,
      })),
    }));
    const whole = DocumentSize.value({ id: "x".repeat(32), rows });
    const slices = [...Slices.of(rows, { id: "x".repeat(32), rows: [] })];
    const widest = Math.max(
      ...slices.map((slice) => DocumentSize.value({ id: "x".repeat(32), rows: slice })),
    );
    FieldLog.print(
      `  ${ROWS} rows of ${FIELDS} fields: ${whole} bytes whole, ${slices.length} slices, widest ${widest}`,
    );
    gate.check(whole > LIMITS.functionArgumentBytes, "the rows do not pass the argument limit");
    gate.check(widest <= LIMITS.functionArgumentBytes, `a slice is ${widest} bytes`);
    gate.check(
      slices.reduce((sum, slice) => sum + slice.length, 0) === ROWS,
      "the slices drop a row",
    );
  }
}
