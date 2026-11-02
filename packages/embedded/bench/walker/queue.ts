/**
 * The sequencer driver's listing, held (the quadratics audit's C3): `count` records queued on one
 * hot field and one on another, over the in-memory deployment (`deployment.ts`). A listing reads
 * the ids it hands out, whatever the hot field's backlog, and the other field is in the first
 * listing, so no batch of the hot field is placed before it.
 */
import { LIMITS } from "../../src/lib/limits";
import type { MutationCtx } from "../../src/component/server";
import { queued } from "../../src/component/jobs";
import { Deployment } from "./deployment";

type Listing = { field: string; ids: string[] }[];

export class QueueCost {
  static async #fill(deployment: Deployment, count: number): Promise<void> {
    await deployment.run("fill", async (ctx: MutationCtx) => {
      const rows = [...Array.from({ length: count }, () => "hot"), "other"];
      for (const [counter, field] of rows.entries())
        await ctx.db.insert("queue", {
          field,
          record: `records|${counter}` as never,
          hex: "0".repeat(32),
          counter,
          needs: 0,
        });
    });
  }

  static async #list(deployment: Deployment): Promise<{ listing: Listing; read: number }> {
    const { result, spent } = await deployment.call<{ term: number; listing: Listing }>(
      "list",
      queued,
      { limit: LIMITS.sequencerBatch, fields: LIMITS.sequencerRunning, running: [], resting: [] },
    );
    return { listing: result.listing, read: spent.documentsRead };
  }

  /** The documents the first listing reads. */
  static async reads(count: number): Promise<number> {
    const deployment = new Deployment();
    await QueueCost.#fill(deployment, count);
    return (await QueueCost.#list(deployment)).read;
  }

  /** The batches placed, listing after listing, until the other field's is placed. */
  static async batches(count: number): Promise<number> {
    const deployment = new Deployment();
    await QueueCost.#fill(deployment, count);
    let placed = 0;
    for (;;) {
      const { listing } = await QueueCost.#list(deployment);
      for (const { field, ids } of listing) {
        placed += 1;
        await deployment.run("place", async (ctx: MutationCtx) => {
          for (const id of ids) await ctx.db.delete(id as never);
        });
        if (field === "other") return placed;
      }
    }
  }
}
