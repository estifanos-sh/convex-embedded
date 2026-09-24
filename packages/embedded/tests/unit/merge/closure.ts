import { readFileSync } from "node:fs";

import { describe, expect, test } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import { Context } from "../../../src/merge/clock";
import { unhex } from "../../../src/merge/identity";
import { GroupAuthor } from "../../testkit/merge/author";

/**
 * A group that waits on a leaf this field has not placed is judged again when the leaf arrives: a
 * context whose digest or leaf heights do not match what was placed is never promoted.
 */

const ALICE = "000000000000000000000000000000a1";
const BOB = "000000000000000000000000000000b2";
type Leaf = { actorId: string; counter: bigint; height: bigint };

const frame = (
  actorId: string,
  counter: bigint,
  context: readonly Leaf[],
  root?: readonly Leaf[],
) => {
  const leaves = (list: readonly Leaf[]) =>
    list.map((leaf) => ({
      actor: unhex(leaf.actorId),
      counter: leaf.counter,
      height: leaf.height,
    }));
  const groupId = new Uint8Array(24);
  groupId.set(unhex(actorId));
  new DataView(groupId.buffer).setBigUint64(16, counter, false);
  const author = new GroupAuthor(
    {
      groupId,
      epoch: 0n,
      authorContextRoot: unhex(new Context(leaves(root ?? context)).root(0n)),
      authorContext: leaves(context),
    },
    "map",
  );
  author.mapAssign(null, `${actorId}:${counter}`, { kind: "string", value: "v" });
  return new Uint8Array(author.finish().bytes);
};

const placed = (engine: FieldEngine) => engine.groupHeights().map(({ groupId }) => groupId);

describe("a waiting group is judged again when its leaf arrives", () => {
  test("a wrong context digest stays unplaced", () => {
    const engine = new FieldEngine();
    const forged = frame(
      BOB,
      0n,
      [{ actorId: ALICE, counter: 0n, height: 1n }],
      [{ actorId: ALICE, counter: 0n, height: 9n }],
    );
    engine.import(forged.slice().buffer, "doc");
    try {
      engine.import(frame(ALICE, 0n, []).slice().buffer, "doc");
    } catch {
      // A refusal of the waiting group is as good as never placing it.
    }
    expect(placed(engine)).toEqual([`${ALICE}:0`]);
  });

  test("a wrong leaf height stays unplaced", () => {
    const engine = new FieldEngine();
    const forged = frame(BOB, 0n, [{ actorId: ALICE, counter: 0n, height: 7n }]);
    engine.import(forged.slice().buffer, "doc");
    try {
      engine.import(frame(ALICE, 0n, []).slice().buffer, "doc");
    } catch {
      // A refusal of the waiting group is as good as never placing it.
    }
    expect(placed(engine)).toEqual([`${ALICE}:0`]);
  });

  test("an honest waiting group is placed once its leaf arrives", () => {
    const engine = new FieldEngine();
    engine.import(
      frame(BOB, 0n, [{ actorId: ALICE, counter: 0n, height: 1n }]).slice().buffer,
      "doc",
    );
    engine.import(frame(ALICE, 0n, []).slice().buffer, "doc");
    expect(placed(engine).sort()).toEqual([`${ALICE}:0`, `${BOB}:0`].sort());
  });
});

type Spec = {
  name: string;
  actor: string;
  counter: number;
  context: { actor: string; counter: number; height: number }[];
};
type Step = {
  deliver?: string;
  restart?: boolean;
  refused?: string;
  states?: Record<string, "placed" | "unplaced">;
};
type Case = { name: string; groups: Spec[]; steps: Step[] };

const corpus: { cases: Case[] } = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/merge/closure/cases.json", import.meta.url),
    "utf8",
  ),
);

const refusal = (run: () => void): string | undefined => {
  try {
    run();
    return undefined;
  } catch (error) {
    return error instanceof Error && "code" in error ? String(error.code) : String(error);
  }
};

describe("protocol/merge/closure", () => {
  for (const { name, groups, steps } of corpus.cases) {
    test(name, () => {
      const frames = new Map(
        groups.map((spec) => [
          spec.name,
          {
            id: `${spec.actor}:${spec.counter}`,
            bytes: frame(
              spec.actor,
              BigInt(spec.counter),
              spec.context.map((leaf) => ({
                actorId: leaf.actor,
                counter: BigInt(leaf.counter),
                height: BigInt(leaf.height),
              })),
            ),
          },
        ]),
      );
      let engine = new FieldEngine();
      for (const step of steps) {
        if (step.restart === true) {
          const snapshot = engine.snapshot();
          const clock = engine.exportClock();
          engine = new FieldEngine();
          if (snapshot !== null) engine.importCheckpoint(snapshot.slice().buffer, clock);
          continue;
        }
        const delivered = frames.get(step.deliver ?? "");
        if (delivered === undefined) throw new Error(`${name}: unknown group`);
        const refused = refusal(() => engine.import(delivered.bytes.slice().buffer, "doc"));
        if (step.refused !== undefined)
          expect(refused, `${name}: ${step.deliver}`).toBe(step.refused);
        for (const [each, state] of Object.entries(step.states ?? {})) {
          expect(placed(engine).includes(frames.get(each)?.id ?? ""), `${name}: ${each}`).toBe(
            state === "placed",
          );
        }
      }
    });
  }
});
