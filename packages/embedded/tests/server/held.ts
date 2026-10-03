import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Fields } from "../../src/component/merge/field";
import { bytesHash } from "../../src/lib/hash";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { concat, hex, unhex } from "../../src/merge/identity";
import { Host, type Address } from "../testkit/hosted";
import { groupId } from "../testkit/typist";

vi.setConfig({ testTimeout: 600_000 });

const RICH = { kind: "text", marks: true } as const;
const encoder = new TextEncoder();

const scalar = (operation: Uint8Array, offset: number) =>
  concat(operation, Uint8Array.of(offset >> 8, offset & 0xff));

/**
 * `count` rich texts, each typed a character a group by its own device, as a demo document's
 * blocks are, with every fold run when `folded`.
 */
async function blocks(host: Host, count: number, folded: boolean): Promise<Address[]> {
  const at: Address[] = [];
  for (let index = 0; index < count; index += 1) {
    const address = { table: "blocks", rowId: `blocks:${index}`, field: "content" };
    // An actor writes one field: each block's writer is its own.
    const actor = unhex(`ab${index.toString(16).padStart(30, "0")}`);
    const clock = new Clock(0n, new Uint8Array(32));
    let after: Uint8Array | null = null;
    for (const [counter, character] of Array.from(
      `paragraph ${index} ${"lorem ".repeat(6)}`,
    ).entries()) {
      const id = groupId(actor, BigInt(counter));
      const frame = new Frame(
        {
          groupId: id,
          epoch: 0n,
          authorContextRoot: unhex(clock.root),
          witness: clock.witness(hex(actor)),
        },
        [{ type: "textInsert", address: null, after, text: encoder.encode(character) }],
      );
      const placed = clock.advance(frame.group, frame.root, frame.witness);
      if (placed === undefined || "refused" in placed) throw new Error("the group did not place");
      after = scalar(concat(id, Uint8Array.of(0)), 0);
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
  if (folded) await host.folds();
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
          return (await new Fields(ctx).fold(field)).engine.materialize("text", RICH);
        }),
      ),
    );
    expect(read.result.map((row) => row.values.content)).toEqual(expected);
    expect(JSON.stringify(read.result.map((row) => row.values.content))).toBe(
      JSON.stringify(expected),
    );
  }
});
