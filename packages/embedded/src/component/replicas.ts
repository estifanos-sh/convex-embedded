import { v } from "convex/values";

import { Changer } from "./changer";
import { ReplicaName } from "./replicaname";
import { Reference } from "../lib/reference";
import type { internal } from "./_generated/api";
import { Retirement } from "./retirement";
import { Replicas } from "./sequenced/replicas";
import { step } from "./server";
import type { Retired } from "../../../../docs/spec/mutations/admission.yaml";
import type { Superseded } from "../../../../docs/spec/sync/peers.yaml";

export const experimental_reuseContext = true;

/** docs/spec/sync/retention.yaml, Retired */
const RELEASE = Reference.encode<typeof internal.steps.release>("steps:release");

/** {@link Retired}, {@link Superseded}; docs/spec/sync/retention.yaml, Silent */
export const retire = step({
  get args() {
    return { replica: v.string() };
  },
  handler: async (ctx, { replica }) => {
    const writer = ReplicaName.held(replica).writer.hex;
    const listed = await ctx.db
      .query("directory")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .collect();
    const changing = new Changer(ctx);
    for (const row of listed) {
      await changing.drop(row);
      await ctx.db.insert("retired", { writer, key: row.key });
    }
    if (
      listed.length === 0 &&
      (await ctx.db
        .query("retired")
        .withIndex("by_writer", (q) => q.eq("writer", writer))
        .first()) === null
    )
      await ctx.db.insert("retired", { writer });
    await Replicas.retire(ctx.db, writer);
    const next = await new Retirement(ctx).step(writer, replica, { kind: "superseded" });
    if (next !== undefined) await ctx.scheduler.runAfter(0, RELEASE, { writer, replica, at: next });
  },
});
