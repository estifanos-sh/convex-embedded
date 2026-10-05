import { expect, test, vi } from "vitest";

import { encoder, Writer } from "../testkit/fold";
import { Host, type Address, type Cost } from "../testkit/hosted";

vi.setConfig({ testTimeout: 1_800_000 });

/** Convex's per-transaction limits, as convex-test enforces them. */
const LIMITS: Cost = {
  queries: 4_096,
  documentsRead: 32_000,
  bytesRead: 16 * 1024 * 1024,
  documentsWritten: 16_000,
  bytesWritten: 16 * 1024 * 1024,
};
const COMMANDS = 256;
const SCALARS = 65_536;

const scalar = (operation: Uint8Array, offset: number) => {
  const id = new Uint8Array(28);
  id.set(operation);
  new DataView(id.buffer).setUint16(26, offset);
  return id;
};

/** The largest groups a push can carry, each pushed onto a field with `history` keystrokes. */
const shapes = {
  /** One insertion of every scalar an insertion may hold. */
  insertion: (writer: Writer, host: Host) =>
    writer.push(host, () => [
      { type: "textInsert", address: null, after: null, text: encoder.encode("x".repeat(SCALARS)) },
    ]),
  /** Every command a group may hold, each an insertion, together every scalar. */
  insertions: (writer: Writer, host: Host) =>
    writer.push(host, (id) =>
      Array.from({ length: COMMANDS }, (_, ordinal) => ({
        type: "textInsert" as const,
        address: null,
        after: ordinal === 0 ? null : scalar(id(ordinal - 1), SCALARS / COMMANDS - 1),
        text: encoder.encode("y".repeat(SCALARS / COMMANDS)),
      })),
    ),
};

/**
 * A push applies its group to the field's arena in its own transaction, so the largest group a
 * push may carry (256 commands, or one insertion of 65,536 scalars) must land within Convex's
 * per-transaction limits beside the admission and log writes the push already makes, on a fresh
 * field and on one with history. Measured, each stays within half of every limit, leaving the
 * application's own reads and writes the rest.
 */
test.each([
  ["insertion", 0],
  ["insertion", 2_000],
  ["insertions", 0],
  ["insertions", 2_000],
] as const)(
  "the largest group (%s) lands within a transaction beside %i groups",
  async (shape, history) => {
    const at: Address = { table: "documents", rowId: "documents:largest", field: "body" };
    const host = new Host();
    const writer = new Writer(at, "text");
    let after: Uint8Array | null = null;
    for (let key = 0; key < history; key += 1) {
      const anchor = after;
      await writer.push(host, (id) => {
        after = scalar(id(0), 0);
        return [{ type: "textInsert", address: null, after: anchor, text: encoder.encode("k") }];
      });
    }
    const { cost } = await shapes[shape](writer, host);
    console.log(JSON.stringify({ shape, history, cost }));
    for (const key of Object.keys(LIMITS) as (keyof Cost)[]) {
      expect(cost[key], key).toBeLessThanOrEqual(LIMITS[key] / 2);
    }
  },
);
