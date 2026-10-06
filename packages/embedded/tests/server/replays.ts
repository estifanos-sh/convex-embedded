import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Host } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 600_000 });

const REPLICA = "0123456789abcdef0123456789abcdef";

/**
 * Law: a request's row is retired with the mutation it settled, when the replica reports that
 * mutation consumed, and by nothing else: after a drawn progress, exactly the rows of the
 * unconsumed mutations remain, and the progress reads a bounded amount per mutation it retires.
 */
test("request rows leave with the mutations their replica consumed, and only then", async () => {
  await hegel.testAsync(async (tc) => {
    const settled = tc.draw(gs.integers({ minValue: 1, maxValue: 48 }));
    const consumed = tc.draw(gs.integers({ minValue: 0, maxValue: settled - 1 }));
    const host = new Host();
    await host.convex.run(async (ctx) => {
      await ctx.db.insert("replicas", {
        replicaId: REPLICA,
        seenSeq: BigInt(settled),
        consumedSeq: 0n,
      });
      for (let seq = 1; seq <= settled; seq += 1) {
        const mutationId = `m:${seq}`;
        await ctx.db.insert("mutations", {
          replicaId: REPLICA,
          commitSeq: BigInt(seq),
          mutationId,
          replayId: mutationId,
          fingerprint: mutationId,
          logicalFingerprint: mutationId,
          settlement: {
            mutationId,
            inserts: [],
            schedules: [],
            uploads: [],
            outcome: "rejected",
            error: { code: "EMBEDDED_REJECTED" },
            merge: [],
            authoritative: [],
          },
        });
        await ctx.db.insert("replays", {
          tokenHash: `token:${seq}`,
          fingerprint: mutationId,
          replicaId: REPLICA,
          mutationId,
        });
      }
    });
    const progressed = await host.measure((ctx) =>
      ctx.runMutation(api.protocol.progress, {
        replicaId: REPLICA,
        consumedSeq: BigInt(consumed),
      }),
    );
    const left = await host.convex.run(async (ctx) =>
      (await ctx.db.query("replays").collect()).map((row) => row.mutationId).sort(),
    );
    const expected = Array.from(
      { length: settled - consumed },
      (_, at) => `m:${consumed + 1 + at}`,
    ).sort();
    expect(left).toEqual(expected);
    expect(progressed.cost.documentsRead).toBeLessThanOrEqual(4 * consumed + 4);
  }, settings(20));
});
