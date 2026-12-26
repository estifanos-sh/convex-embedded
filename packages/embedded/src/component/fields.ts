import { v } from "convex/values";

import { internalQuery } from "./server";
import { Signers } from "./signers";
import type { Era } from "../sequence/room/rank";
import type { Usage } from "../lib/limit";
import { Meter } from "./meter";
import type { Snapshot } from "../../../../docs/spec/fields/log.yaml";

export const experimental_reuseContext = true;

/** {@link Snapshot}; docs/spec/sync/push.yaml, Chained */
export const snapshot = internalQuery({
  get args() {
    return {
      signers: v.array(
        v.object({
          room: v.string(),
          anchor: v.number(),
          log: v.string(),
          account: v.number(),
          device: v.number(),
        }),
      ),
    };
  },
  get returns() {
    return v.object({
      signers: v.array(
        v.union(
          v.null(),
          v.object({
            key: v.bytes(),
            era: v.object({ successions: v.number(), removals: v.number() }),
          }),
        ),
      ),
      at: v.int64(),
    });
  },
  handler: async (ctx, { signers }) => {
    const found = new Signers(ctx);
    const meter = new Meter(ctx);
    const keys: ({ key: ArrayBuffer; era: Era } | null)[] = [];
    // docs/spec/runtime/meta.yaml, Uncharged
    let costliest: Partial<Usage> = {};
    for (const named of signers) {
      const metrics = await meter.metrics();
      if (keys.length > 0 && Meter.short(metrics, costliest) !== undefined) break;
      const signer = await found.find(named);
      keys.push(signer === undefined ? null : { key: signer.key.slice().buffer, era: signer.era });
      costliest = Meter.most(costliest, Meter.usage(metrics), await meter.used());
    }
    return { signers: keys, at: ctx.meta.getSnapshotTs() };
  },
});
