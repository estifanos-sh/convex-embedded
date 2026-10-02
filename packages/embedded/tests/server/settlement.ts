import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { hashValue } from "../../src/lib/hash";
import { record } from "../../src/lib/record";
import { REPLAY_FIELD } from "../../src/server/replay";
import { settings } from "../testkit/merge/history";
import { Notes } from "../testkit/notes";

vi.setConfig({ testTimeout: 600_000 });

/**
 * One replica's replays of a write, some carrying an insert the deployment's run never makes,
 * pushed in order, retried, and called directly, against a model: a replay whose carried inserts
 * diverge fails every direct call and records nothing, and settles through the push endpoint as
 * `EMBEDDED_DIVERGENCE` on its first answer; any other applies; a retry answers the first
 * settlement, with the rows it names as they stand now, and runs nothing; and the row ends as the
 * applied replays left it.
 */

const runtime = {
  schemaHash: "schema",
  moduleGraphHash: "modules",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};

async function request(id: string, index: number, diverges: boolean) {
  const mutationId = `ada:${index}`;
  return {
    kind: "mutation" as const,
    functionName: "notes:set",
    args: { id, field: "a", value: index + 1 },
    replicaId: "1".padStart(32, "0"),
    commitSeq: BigInt(index + 1),
    consumedSeq: 0n,
    mutationId,
    replayId: mutationId,
    logicalFingerprint: mutationId,
    runtime,
    resultHash: await hashValue(null),
    mutationTime: 1,
    randomSeed: "seed",
    inserts: diverges ? [{ mutationId, ordinal: 0, table: "notes" }] : [],
    reads: [],
    schedules: [],
    uploads: [],
    merge: [],
    revisionCheckpoints: [],
    afterImages: [],
  };
}

/** A settlement without the rows it names, which a retry reads again. */
function verdict(settlement: unknown): unknown {
  const { authoritative: _rows, ...rest } = record(settlement) ?? {};
  return rest;
}

test("a replay whose carried inserts the deployment never makes settles as a divergence once", async () => {
  await hegel.testAsync(async (tc) => {
    const notes = new Notes();
    const id = await notes.run<string>("notes:seed", {});
    const length = tc.draw(gs.integers({ minValue: 1, maxValue: 6 }));
    const diverges = Array.from({ length }, () => tc.draw(gs.booleans()));
    const settlements = new Map<number, unknown>();
    let pushed = 0;
    let a = 0;
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 16 }));
    for (let step = 0; step < steps || pushed < length; step += 1) {
      const kind =
        step >= steps ? "push" : tc.draw(gs.sampledFrom(["push", "retry", "direct"] as const));
      if (kind === "push" && pushed < length) {
        const index = pushed;
        pushed += 1;
        const settled = await notes.run(
          "notes:push",
          { request: await request(id, index, diverges[index] === true) },
          "ada",
        );
        expect(settled).toMatchObject(
          diverges[index] === true
            ? { outcome: "rejected", error: { code: "EMBEDDED_DIVERGENCE" } }
            : { outcome: "applied" },
        );
        if (diverges[index] !== true) a = index + 1;
        settlements.set(index, settled);
      } else if (kind === "retry" && pushed > 0) {
        const index = tc.draw(gs.integers({ minValue: 0, maxValue: pushed - 1 }));
        const retried = await notes.run(
          "notes:push",
          { request: await request(id, index, diverges[index] === true) },
          "ada",
        );
        expect(verdict(retried)).toEqual(verdict(settlements.get(index)));
      } else if (kind === "direct") {
        const index = tc.draw(gs.integers({ minValue: 0, maxValue: Math.min(pushed, length - 1) }));
        const {
          kind: _kind,
          functionName: _name,
          args,
          ...replay
        } = await request(id, index, diverges[index] === true);
        const call = notes.run("notes:set", { ...args, [REPLAY_FIELD]: replay }, "ada");
        if (diverges[index] === true) await expect(call).rejects.toThrow("EMBEDDED_DIVERGENCE");
        else if (settlements.has(index)) await expect(call).rejects.toThrow("EMBEDDED_DUPLICATE");
        else {
          settlements.set(index, await call);
          a = index + 1;
          pushed += 1;
        }
      }
      expect(await notes.run("notes:read", { id })).toMatchObject({ a });
    }
  }, settings(40));
});

/**
 * A replay whose own reads moved settles as the conflict they are, even when the deployment's run
 * of the handler, reading what moved, authors a collaborative insert the device's run never
 * carried: the witnesses are judged before the carried effects. With no witness of the read, the
 * same mismatch is the forged effect it looks like, and nothing applies.
 */
test("a replay whose reads moved settles as a conflict, not a refused merge effect", async () => {
  await hegel.testAsync(async (tc) => {
    const notes = new Notes();
    const id = await notes.run<string>("notes:seed", {});
    const witnessed = tc.draw(gs.booleans());
    await notes.run("notes:remove", { id });
    const mutationId = "ada:0";
    const settled = await notes.run(
      "notes:push",
      {
        request: {
          ...(await request(id, 0, false)),
          functionName: "notes:touch",
          args: { id },
          mutationId,
          replayId: mutationId,
          logicalFingerprint: mutationId,
          reads: witnessed
            ? [
                {
                  kind: "point",
                  table: "notes",
                  rowId: id,
                  plainHash: "held",
                  fields: ["b"],
                  merge: [],
                },
              ]
            : [],
        },
      },
      "ada",
    );
    if (witnessed) {
      expect(settled).toMatchObject({ outcome: "conflict", error: { code: "EMBEDDED_CONFLICT" } });
      // The card only the deployment's run inserted is rolled back with it, so no row names it.
      expect(JSON.stringify(settled)).not.toContain('"cards"');
    } else {
      expect(settled).not.toMatchObject({ outcome: "applied" });
      expect(settled).not.toMatchObject({ outcome: "conflict" });
    }
    expect(await notes.run("notes:read", { id })).toBeNull();
  }, settings(10));
});
