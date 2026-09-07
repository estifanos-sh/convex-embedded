import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";

import { describe, expect, it } from "vitest";

import { Scheduler, type ActorState, type Receipt } from "../../../src/kernel/scheduler.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/durability.json", import.meta.url),
    "utf8",
  ),
) as {
  lineages: { label: string; kind: string; table?: string; hostedRowId?: string; field?: string }[];
  orderingCases: {
    name: string;
    initialActors: {
      lineage: string;
      epoch: number;
      actor: string;
      counter: number;
      height: number;
    }[];
    initialReceipts: {
      lineage: string;
      epoch: number;
      actors: { actor: string; counter: number; height: number }[];
      provenance: Receipt["provenance"];
    }[];
    envelopes: { id: string; lineage: string; fullHex: string }[];
    steps: any[];
  }[];
};

const frame = (text: string): Buffer => {
  const utf8 = Buffer.from(text, "utf8");
  const length = Buffer.alloc(4);
  length.writeUInt32BE(utf8.length);
  return Buffer.concat([length, utf8]);
};

/**
 * `FieldLineageKey` for a final lineage, framed part by part.
 *
 * Derived here rather than read from the fixture: the scheduler's whole model rests on being able
 * to compute a context root, and a test that took the key on trust would not be checking that.
 */
const lineageKey = (lineage: {
  table?: string;
  hostedRowId?: string;
  field?: string;
}): Uint8Array => {
  const body = Buffer.concat([
    frame(lineage.table ?? ""),
    frame(lineage.hostedRowId ?? ""),
    frame(lineage.field ?? ""),
  ]);
  const bodyLength = Buffer.alloc(4);
  bodyLength.writeUInt32BE(body.length);
  return new Uint8Array(
    createHash("sha256")
      .update(Buffer.from("convex-crdt/field-lineage-key/v1\0", "utf8"))
      .update(Buffer.from([0]))
      .update(bodyLength)
      .update(body)
      .digest(),
  );
};

const actorMap = (
  actors: readonly { actor: string; counter: number; height: number }[],
): ReadonlyMap<string, ActorState> =>
  new Map(
    actors.map((actor) => [
      actor.actor,
      { counter: BigInt(actor.counter), height: BigInt(actor.height) },
    ]),
  );

describe("causal scheduling of the local outbox", () => {
  for (const scenario of corpus.orderingCases) {
    it(scenario.name, async () => {
      const label = scenario.envelopes[0]!.lineage;
      const lineage = corpus.lineages.find((each) => each.label === label)!;
      const key = lineageKey(lineage);
      const epoch = BigInt(scenario.initialActors[0]?.epoch ?? 1);

      const scheduler = await Scheduler.open(
        key,
        epoch,
        scenario.initialActors.map((actor) => ({
          actorHex: actor.actor,
          counter: BigInt(actor.counter),
          height: BigInt(actor.height),
        })),
        scenario.initialReceipts.map((receipt) => ({
          actors: actorMap(receipt.actors),
          provenance: receipt.provenance,
        })),
        scenario.envelopes,
      );
      // Every clock the host can prove is a candidate for reading an envelope's own component back.
      scheduler.registerCandidate(actorMap(scenario.initialActors));
      for (const receipt of scenario.initialReceipts) {
        scheduler.registerCandidate(actorMap(receipt.actors));
      }

      for (const [index, step] of scenario.steps.entries()) {
        const at = `${scenario.name} step ${index} (${step.type})`;
        if (step.type === "eligible") {
          expect(await scheduler.eligible(), at).toEqual([...step.expected].sort());
        } else if (step.type === "offer") {
          expect(await scheduler.offer(step.envelope, step.loseResponse === true), at).toBe(
            step.expected,
          );
        } else if (step.type === "submit") {
          expect(await scheduler.submit(step.envelope), at).toBe(step.expected);
        } else if (step.type === "installReceipt") {
          expect(await scheduler.installReceipt(step.envelope), at).toBe(step.expected);
        } else if (step.type === "installRefusal") {
          expect(await scheduler.installRefusal(step.envelope), at).toBe(step.expected);
        } else if (step.type === "reopen") {
          scheduler.reopen();
        } else if (step.type === "schedulerState") {
          expect(scheduler.schedulerState(), at).toEqual({
            submitted: [...step.expected.submitted].sort(),
            parked: [...step.expected.parked].sort(),
            installed: [...step.expected.installed].sort(),
            blocked: [...step.expected.blocked].sort(),
          });
        } else if (step.type === "hostState") {
          expect(scheduler.hostState(), at).toEqual(step.expected);
        } else {
          throw new Error(`${at}: unknown step type`);
        }
      }
    });
  }

  it("stops pipelining across a reopen, because submission is not settlement", async () => {
    // The fixture only reopens after its dependent has already parked, so the parking hides this.
    // A dependent whose sole proof is a prerequisite this replica submitted must stop being
    // eligible when the replica restarts: after a crash it no longer knows the prerequisite ever
    // reached anyone, and offering the child would spend a round trip to be told so.
    const scenario = corpus.orderingCases.find((each) => each.name.startsWith("submitted causal"))!;
    const lineage = corpus.lineages.find((each) => each.label === scenario.envelopes[0]!.lineage)!;
    const scheduler = await Scheduler.open(
      lineageKey(lineage),
      BigInt(scenario.initialActors[0]!.epoch),
      scenario.initialActors.map((actor) => ({
        actorHex: actor.actor,
        counter: BigInt(actor.counter),
        height: BigInt(actor.height),
      })),
      [],
      scenario.envelopes,
    );
    scheduler.registerCandidate(actorMap(scenario.initialActors));

    expect(await scheduler.eligible()).toEqual(["pipeline-parent"]);
    await scheduler.submit("pipeline-parent");
    expect(await scheduler.eligible()).toEqual(["pipeline-child"]);
    scheduler.reopen();
    expect(await scheduler.eligible()).toEqual([]);
    // And installing the receipt proves it durably, so the child becomes eligible again.
    await scheduler.installReceipt("pipeline-parent");
    expect(await scheduler.eligible()).toEqual(["pipeline-child"]);
  });

  it("never stores a group body on the deployment", () => {
    // The outbox is the sole durable owner of authored bytes until a terminal receipt lands, so
    // every host-state assertion in the fixture reads zero body rows.
    const rows = corpus.orderingCases.flatMap((scenario) =>
      scenario.steps
        .filter((step) => step.type === "hostState")
        .map((step) => step.expected.bodyRows),
    );
    expect(rows.length).toBeGreaterThan(0);
    expect([...new Set(rows)]).toEqual([0]);
  });
});
