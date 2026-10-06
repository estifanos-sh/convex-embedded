import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { bytesHash } from "../../src/lib/hash";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { concat, hex, unhex } from "../../src/merge/identity";
import { Host, type Address } from "../testkit/hosted";
import { Scaling } from "../testkit/scaling";
import { groupId } from "../testkit/typist";

vi.setConfig({ testTimeout: 600_000 });

const RICH = { kind: "text", marks: true } as const;
const encoder = new TextEncoder();

const scalar = (operation: Uint8Array, offset: number) =>
  concat(operation, Uint8Array.of(offset >> 8, offset & 0xff));

/**
 * `count` rich texts, each typed `typed` characters a group by its own device, as a demo
 * document's blocks are, with every fold run when `folded`.
 */
async function blocks(
  host: Host,
  count: number,
  folded: boolean,
  typed = 48,
  kept = typed,
): Promise<Address[]> {
  const at: Address[] = [];
  for (let index = 0; index < count; index += 1) {
    const address = { table: "blocks", rowId: `blocks:${index}`, field: "content" };
    // An actor writes one field: each block's writer is its own.
    const actor = unhex(`ab${index.toString(16).padStart(30, "0")}`);
    const clock = new Clock(new Uint8Array(32));
    let after: Uint8Array | null = null;
    let erased: Uint8Array | null = null;
    for (let counter = 0; counter < typed; counter += 1) {
      const id = groupId(actor, BigInt(counter));
      // Past `kept` keys, every other key types a character and the next erases it.
      const erase = counter >= kept && erased !== null;
      const frame = new Frame(
        {
          groupId: id,
          authorContextRoot: unhex(clock.root),
          witness: clock.witness(hex(actor)),
        },
        [
          erase
            ? { type: "textRetract", address: null, scalarIds: [erased ?? new Uint8Array(28)] }
            : { type: "textInsert", address: null, after, text: encoder.encode("l") },
        ],
      );
      const placed = clock.advance(frame.group, frame.root, frame.witness);
      if (placed === undefined || "refused" in placed) throw new Error("the group did not place");
      const written = scalar(concat(id, Uint8Array.of(0, 0)), 0);
      if (erase) erased = null;
      else if (counter >= kept) erased = written;
      else after = written;
      const payload = frame.bytes.slice().buffer;
      const hash = await bytesHash(payload);
      await host.push([
        {
          effectId: `held:${index}:${counter}`,
          actorId: hex(actor),
          ...address,
          kind: "text",
          payload,
          hash,
          intent: { op: "merge", updateHash: hash },
        },
      ]);
    }
    at.push(address);
  }
  if (folded) await host.scheduled();
  return at;
}

/**
 * A reader opening a document reads every block's rich text in one query, as the demo's list
 * does: each reads through the field's arena as its history does, and the query stays inside
 * one transaction's reads.
 */
test("a document's rich block texts read in one query as their histories do", async () => {
  for (const folded of [false, true]) {
    const host = new Host();
    const at = await blocks(host, 61, folded);
    const read = await host.measure((ctx) =>
      ctx.runQuery(api.protocol.materialize, {
        rows: at.map(({ table, rowId, field }) => ({
          table,
          rowId,
          fields: [field],
          shapes: { [field]: RICH },
        })),
      }),
    );
    console.info(JSON.stringify({ folded, cost: read.cost, ms: read.ms }));
    const expected = await host.convex.run(async (ctx) =>
      Promise.all(
        at.map(async (address) => {
          const field = await ctx.db.get(await host.fieldIdIn(ctx, address));
          if (field === null) return undefined;
          return host.logged(field._id).materialize("text", RICH);
        }),
      ),
    );
    expect(read.result.map((row) => row.values.content)).toEqual(expected);
    expect(JSON.stringify(read.result.map((row) => row.values.content))).toBe(
      JSON.stringify(expected),
    );
  }
});

/** Convex's limit on the index reads one function execution makes. */
const READS = 4096;

/**
 * The index reads one query makes reading `count` rich block texts, each typed `typed` keys of
 * which `kept` stay.
 */
async function reads(count: number, typed: number, kept = typed): Promise<number> {
  const host = new Host();
  const at = await blocks(host, count, false, typed, kept);
  const read = await host.measure((ctx) =>
    ctx.runQuery(api.protocol.materialize, {
      rows: at.map(({ table, rowId, field }) => ({
        table,
        rowId,
        fields: [field],
        shapes: { [field]: RICH },
      })),
    }),
  );
  expect(read.result.map((row) => row.values.content)).toEqual(
    at.map(() => ({ text: "l".repeat(kept), marks: [] })),
  );
  return read.cost.queries;
}

/**
 * A rich text's hosted read makes index reads bounded by what it renders, never by the history
 * typed into it: 8 blocks keep 8 characters each while drawn pairs of keystrokes, each typing a
 * character and the next erasing it, grow their history, every keystroke a group as the demo's
 * are, and the read's index reads hold level as the pairs scale.
 */
test("rich block texts read in the same index reads whatever their typed history", async () => {
  await new Scaling([Scaling.constant("pairs", 20, 40)], { slack: { queries: 16 } }).run(
    3,
    async (shape) => ({ queries: await reads(8, 8 + 2 * (shape["pairs"] ?? 0), 8) }),
  );
}, 1_800_000);

/**
 * A page of a document's rich blocks — 64 of them, as the demo's body reads a page — reads their
 * texts in a quarter of Convex's per-function read limit, leaving the page's own reads the rest.
 */
test("a page of 64 rich block texts reads inside a quarter of one function's index reads", async () => {
  const page = await reads(64, 48);
  console.info(JSON.stringify({ page }));
  expect(page).toBeLessThanOrEqual(READS / 4);
}, 600_000);
