/**
 * What opening a snapshot of a list field costs the deployment at the list's size, held (the
 * quadratics audit's C10): a list of `n` plain strings, and a list of `n` ids minted for another
 * table, each filed as a replay inserted it, over the in-memory deployment (`deployment.ts`). The
 * open answers one page of the pinned tree and the ids its value names, where the field's validator
 * types `v.id`; a field whose validator holds none names none, so it reads no more than a page.
 * A page ends past `snapshotBytes` and a field's value is within a megabyte, so the plain list's
 * sizes are fat strings, a page full at the first and a quarter of the largest value allows more
 * at the second; the ids' are a tenth apart, each reading its mints pages.
 */
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Minted } from "../../src/lib/minted";
import { Writer } from "../../src/sequence/id";
import { Base } from "../../src/component/sequenced/base";
import { Capabilities } from "../../src/component/sequenced/capabilities";
import { Hosted } from "../../src/component/sequenced/hosted";
import { Insertions } from "../../src/component/sequenced/insertions";
import { Writes } from "../../src/component/sequenced/writes";
import { open } from "../../src/component/sequencer";
import type { MutationCtx } from "../../src/component/server";
import type { Kind } from "../../src/sequence/schema";
import { Deployment } from "./deployment";

const KIND: Kind = { kind: "list", item: { kind: "value" } };
const FIELD = "papers|p1|blocks";
const PLACE = { table: "papers", rowId: "p1", field: "blocks" };

/** What one open spent, and the pairs it answered. */
export interface Opened {
  readonly documents: number;
  readonly read: number;
  readonly named: number;
}

export class OpenCost {
  static async open(this: void, n: number, ids: boolean): Promise<Opened> {
    const deployment = new Deployment();
    const minted = Array.from({ length: n }, (_, at) => {
      const bits = new Uint8Array(16);
      bits.fill(7, 0, 8);
      new DataView(bits.buffer).setBigUint64(8, BigInt(at));
      return Minted.text("blocks", bits);
    });
    const value = ids
      ? minted
      : Array.from({ length: n }, (_, at) =>
          `block ${at.toString().padStart(8, "0")} of the paper `.padEnd(200, "-"),
        );
    const hosted = new Hosted(FIELD, KIND);
    await deployment.run("stamp", async (ctx: MutationCtx) => {
      await ctx.db.insert("contracts", { wire: CURRENT_WIRE_CONTRACT_ID, resetting: false });
    });
    await deployment.run("seed", async (ctx: MutationCtx) => {
      const start = Writes.empty(FIELD, KIND, PLACE);
      await hosted.write(ctx, Base.empty(KIND), value, start, true, undefined);
      await new Writes(ctx.db).ensure();
    });
    if (ids)
      await deployment.run("insert", (ctx: MutationCtx) =>
        new Insertions(ctx.db).insert(
          minted.map((lineage, at) => ({
            table: "blocks",
            id: `blocks|h${at}`,
            ordinal: at,
            lineage,
          })),
          0,
          "owner",
        ),
      );
    const { result: cap } = await deployment.run("cap", async (ctx: MutationCtx) =>
      (await Capabilities.open(ctx.db)).cap(undefined, FIELD, 0),
    );
    const { result, spent } = await deployment.call<{ named?: unknown[] }[]>("open", open, {
      writer: Writer.replica("reader").bytes.slice().buffer,
      fields: [{ field: FIELD, pending: [], seq: 0, cap }],
      ids: ids ? [{ table: PLACE.table, field: PLACE.field }] : [],
    });
    const answered = result[0]?.named;
    if (!Array.isArray(answered))
      throw new Error(`the open answered no pairs: ${JSON.stringify(result[0]).slice(0, 300)}`);
    return { documents: spent.documentsRead, read: spent.bytesRead, named: answered.length };
  }

  static async lines(this: void): Promise<{ lines: string[]; flat: boolean }> {
    const lines: string[] = [];
    for (const [field, ids, bound, sizes] of [
      ["without v.id", false, 2, [500, 2_000]],
      ["with v.id", true, 12, [400, 4_000]],
    ] as const) {
      const [few, many] = [await OpenCost.open(sizes[0], ids), await OpenCost.open(sizes[1], ids)];
      for (const [name, count] of [
        ["documents", (cost: Opened) => cost.documents],
        ["bytes", (cost: Opened) => cost.read],
      ] as const) {
        const [at, atM] = [count(few), count(many)];
        lines.push(
          `gate ${JSON.stringify({ item: "C10", gate: `snapshot open ${name} (${field}) (TS)`, unit: `${name} a snapshot open reads`, n: sizes[0], m: sizes[1], at, atM, bound: `<= ${bound}x`, pass: atM <= bound * Math.max(at, 1) })}`,
        );
      }
    }
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }
}
