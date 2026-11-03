/**
 * A replica's release point moved across `count` counters whose first holds more queued record
 * rows than one slice reads ({@link ReleaseLaw}), over the in-memory deployment (`deployment.ts`):
 * the `sequencer.release` job's slices, guarded at four per row, the record rows they read, those
 * a later slice read again, and the rows it left.
 */
import { getFunctionName } from "convex/server";

import { record } from "../../src/lib/record";
import * as sequencer from "../../src/component/sequencer";
import { Stamp } from "../../src/component/stamp";
import type { MutationCtx } from "../../src/component/server";
import { Deployment } from "./deployment";
import type { Release as ReleaseLaw } from "../../../../docs/spec/storage/component/records.md";

const QUEUED = 24;

export interface ReleaseCount {
  readonly slices: number;
  readonly read: number;
  readonly again: number;
  readonly left: number;
}

export class ReleaseCost {
  static async run(count: number): Promise<ReleaseCount> {
    const deployment = new Deployment();
    const hex = "1".repeat(32);
    const empty = new ArrayBuffer(0);
    await deployment.run("plant", async (ctx: MutationCtx) => {
      await Stamp.admit(ctx);
      const row = (counter: number, field: string) =>
        ctx.db.insert("records", {
          field,
          writer: empty,
          hex,
          counter,
          base: 0,
          clock: 0,
          merged: true,
          changes: empty,
        });
      for (let at = 0; at < QUEUED; at++) {
        const field = `queued-${String(at).padStart(2, "0")}`;
        const id = await row(0, field);
        await ctx.db.insert("queue", { field, record: id, hex, counter: 0, needs: 0 });
      }
      for (let counter = 1; counter <= count; counter++) {
        await row(counter, "field");
        await ctx.db.insert("replaced", { field: "field", hex, counter, entry: empty });
      }
    });
    await deployment.call("release", sequencer.release, { hex, from: 0, to: count + 1 });
    const guard = 4 * (QUEUED + 2 * count);
    let slices = 1;
    for (;;) {
      const job = deployment.jobs.shift();
      if (job === undefined || slices >= guard) break;
      if (getFunctionName(job.fn as never) !== "sequencer:release") continue;
      await deployment.call("release", sequencer.release, record(job.args) ?? {});
      slices += 1;
    }
    const read = (deployment.spent.get("release") ?? []).reduce(
      (sum, spent) => sum + (spent.tables.get("records")?.docs ?? 0),
      0,
    );
    const counts = deployment.tables.counts();
    const left = (counts.records ?? 0) - QUEUED + (counts.replaced ?? 0);
    return { slices, read, again: read - (QUEUED + count), left };
  }
}
