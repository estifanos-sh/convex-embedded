/**
 * The drop batch's check of what queued records name, held (the quadratics audit's C4): `count`
 * records queued on one field, each naming one id, and one run of due tombstones, half of them
 * named, over the in-memory deployment (`deployment.ts`). A batch reads what the due runs name,
 * whatever the field's backlog.
 */
import { Id, Writer } from "../../src/sequence/id";
import type { MutationCtx } from "../../src/component/server";
import { Named } from "../../src/component/sequenced/named";
import { Deployment } from "./deployment";

const DUE = 16;

export class NamesCost {
  /** The documents `Named.free` reads for a due run of `DUE` tombstones, `count` records queued. */
  static async reads(count: number): Promise<number> {
    const deployment = new Deployment();
    const writer = Writer.replica("names");
    await deployment.run("fill", async (ctx: MutationCtx) => {
      for (let at = 0; at < count; at++) {
        const entry = await ctx.db.insert("queue", {
          field: "hot",
          record: `records|${at}` as never,
          hex: "0".repeat(32),
          counter: at,
          needs: 0,
        });
        await ctx.db.insert("queueNames", {
          field: "hot",
          writer: writer.hex,
          clock: 10 * at,
          entry,
        });
      }
    });
    const due: [Id, number][] = Array.from({ length: DUE }, (_, at): [Id, number] => [
      new Id(writer, 10 * Math.floor((at * count) / DUE) + (at % 2 === 0 ? 0 : 3)),
      2,
    ]);
    const { result, spent } = await deployment.run("free", (ctx: MutationCtx) =>
      Named.free(ctx.db, "hot", due),
    );
    if (result.length !== DUE / 2)
      throw new Error(`queue names: ${result.length} runs free, ${DUE / 2} expected`);
    return spent.documentsRead;
  }
}
