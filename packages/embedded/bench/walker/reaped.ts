/**
 * A sweep owed to a detached field, run before or after its pass collected the field whole
 * ({@link Instead}), over the in-memory deployment (`deployment.ts`): no job fails, nothing is left.
 */
import { getFunctionName } from "convex/server";

import { internal } from "../../src/component/_generated/api";
import { record } from "../../src/lib/record";
import * as jobs from "../../src/component/jobs";
import * as sequencer from "../../src/component/sequencer";
import { Sweeps } from "../../src/component/sequenced/sweeps";
import { Stamp } from "../../src/component/stamp";
import type { MutationCtx } from "../../src/component/server";
import { Deployment } from "./deployment";
import type { Instead } from "../../../../docs/spec/fields/detached.yaml";

type Job = { fn: unknown; args: unknown };

export interface Reaped {
  readonly left: number;
  readonly failed: number;
}

export class ReapedSweep {
  static async run(count: number, reapFirst: boolean): Promise<Reaped> {
    const deployment = new Deployment();
    await deployment.run("detach", async (ctx: MutationCtx) => {
      await Stamp.admit(ctx);
      for (let at = 0; at < count; at++) {
        const field = `field-${at}`;
        await ctx.db.insert("heads", { field, seq: 3, count: 0, prior: 0, dropped: 0 });
        await ctx.db.insert("versions", { field, seq: 0, pages: 0 });
        await ctx.db.insert("versions", { field, seq: 3, pages: 0 });
        await ctx.db.insert("floors", { field, floor: 3 });
        await Sweeps.wake(ctx, field, 3);
        await ctx.db.insert("detached", {
          field,
          running: true,
          job: await ctx.scheduler.runAfter(0, internal.jobs.reap, { field }),
        });
      }
    });
    let failed = 0;
    const named = (job: Job) => getFunctionName(job.fn as never);
    for (;;) {
      const at = deployment.jobs.findIndex((job) => (named(job) === "jobs:reap") === reapFirst);
      const job = deployment.jobs.splice(at === -1 ? 0 : at, 1)[0];
      if (job === undefined) break;
      const [module, name] = named(job).split(":");
      const fn = Reflect.get(module === "jobs" ? jobs : sequencer, name ?? "");
      try {
        await deployment.call(name ?? "", fn, record(job.args) ?? {});
      } catch {
        failed += 1;
      }
    }
    const left = Object.entries(deployment.tables.counts())
      .filter(([table]) => table !== "contracts" && table !== "epochs")
      .reduce((sum, [, each]) => sum + each, 0);
    return { left, failed };
  }
}
