import { readFileSync } from "node:fs";

import { describe, expect, test } from "vitest";

import { Admission } from "../../../src/component/merge/admission";
import { Effects } from "../../../src/component/merge/effect";
import { FieldEngine } from "../../../src/component/merge/engine";
import { Fields } from "../../../src/component/merge/field";
import { Rows } from "../../../src/component/merge/rows";
import type { MutationCtx } from "../../../src/component/server";
import { Frame } from "../../../src/merge/frame";
import { Clock, Context } from "../../../src/merge/clock";
import { unhex } from "../../../src/merge/identity";
import { commitContext } from "../../testkit/commit";
import { database } from "../../testkit/database";
import { GroupAuthor } from "../../testkit/merge/author";
import { forged } from "../../testkit/value";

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
  scope: { readonly epoch: bigint; readonly rootEpoch: bigint } = { epoch: 0n, rootEpoch: 0n },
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
      epoch: scope.epoch,
      authorContextRoot: unhex(new Context(leaves(root ?? context)).root(scope.rootEpoch)),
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
    const engine = new FieldEngine(0n);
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
    const engine = new FieldEngine(0n);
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
    const engine = new FieldEngine(0n);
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
  epoch?: number;
  rootEpoch?: number;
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

const scopeOf = (spec: Spec) => ({
  epoch: BigInt(spec.epoch ?? 0),
  rootEpoch: BigInt(spec.rootEpoch ?? spec.epoch ?? 0),
});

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
              undefined,
              scopeOf(spec),
            ),
          },
        ]),
      );
      let engine = new FieldEngine(0n);
      for (const step of steps) {
        if (step.restart === true) {
          const snapshot = engine.snapshot();
          const clock = engine.exportClock();
          engine = new FieldEngine(0n);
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

/**
 * The same corpus through hosted quick-path admission: each group judged from the rows it names
 * and the head cuts it reads, placed by writing its rows. A deferred group is its author's to push
 * again, which this runner does after every placement. None may fall back to the fold.
 */
describe("protocol/merge/closure through hosted rows", () => {
  for (const { name, groups, steps } of corpus.cases) {
    test(name, async () => {
      const frames = new Map(
        groups.map((spec) => [
          spec.name,
          Frame.decode(
            frame(
              spec.actor,
              BigInt(spec.counter),
              spec.context.map((leaf) => ({
                actorId: leaf.actor,
                counter: BigInt(leaf.counter),
                height: BigInt(leaf.height),
              })),
              undefined,
              scopeOf(spec),
            ),
          ),
        ]),
      );
      const ctx = forged<MutationCtx>(commitContext(database({})));
      const field = await new Fields<MutationCtx>(ctx).create(
        { table: "documents", rowId: "documents:1", field: "body" },
        "doc",
        0,
      );
      const effects = new Effects<MutationCtx>(ctx);
      const placed = new Set<string>();
      const deferred = new Set<string>();
      const push = async (delivered: Frame): Promise<string | undefined> => {
        const rows = await Rows.open(ctx, field, [delivered]);
        const judged = new Admission(rows, "map").judge([delivered], new Set());
        if ("unknown" in judged) throw new Error(`${name}: the quick path folded`);
        if ("deferred" in judged) {
          deferred.add(delivered.group.id);
          return undefined;
        }
        deferred.delete(delivered.group.id);
        if ("refused" in judged) return judged.refused;
        await effects.append(field, `effect:${delivered.group.id}`, judged.placed);
        for (const each of judged.placed) placed.add(each.groupId);
        return undefined;
      };
      const byId = new Map([...frames.values()].map((each) => [each.group.id, each]));
      for (const step of steps) {
        if (step.restart === true) continue;
        const delivered = frames.get(step.deliver ?? "");
        if (delivered === undefined) throw new Error(`${name}: unknown group`);
        const refused = await push(delivered);
        if (step.refused !== undefined)
          expect(refused, `${name}: ${step.deliver}`).toBe(step.refused);
        for (let retried = true; retried;) {
          retried = false;
          for (const id of [...deferred]) {
            const waiting = byId.get(id);
            if (waiting === undefined) continue;
            await push(waiting);
            if (!deferred.has(id)) retried = true;
          }
        }
        for (const [each, state] of Object.entries(step.states ?? {})) {
          const id = frames.get(each)?.group.id ?? "";
          expect(placed.has(id), `${name}: ${each}`).toBe(state === "placed");
        }
      }
    });
  }
});

describe("a group row without a root", () => {
  test("is judged on the folded field, not refused", async () => {
    const ctx = forged<MutationCtx>(commitContext(database({})));
    const field = await new Fields<MutationCtx>(ctx).create(
      { table: "documents", rowId: "documents:1", field: "body" },
      "doc",
      0,
    );
    const effects = new Effects<MutationCtx>(ctx);
    const a0 = Frame.decode(frame(ALICE, 0n, []));
    const b0 = Frame.decode(frame(BOB, 0n, [{ actorId: ALICE, counter: 0n, height: 1n }]));
    const c0 = Frame.decode(
      frame("000000000000000000000000000000c3", 0n, [
        { actorId: ALICE, counter: 0n, height: 1n },
        { actorId: BOB, counter: 0n, height: 2n },
      ]),
    );
    for (const each of [a0, b0]) {
      const judged = new Admission(await Rows.open(ctx, field, [each]), "map").judge(
        [each],
        new Set(),
      );
      if (!("placed" in judged)) throw new Error("the seed was not placed");
      await effects.append(field, `effect:${each.group.id}`, judged.placed);
    }
    const row = await ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
        q.eq("fieldId", field._id).eq("epoch", 0).eq("groupId", b0.group.id),
      )
      .unique();
    if (row === null) throw new Error("the group row was written");
    await ctx.db.patch("groups", row._id, { root: undefined });
    const judged = new Admission(await Rows.open(ctx, field, [c0]), "map").judge([c0], new Set());
    expect(judged).toEqual({ unknown: true });
  });
});

describe("a group naming another epoch", () => {
  test("is refused foreignEpoch on replay and import alike, typed", () => {
    const foreign = frame(BOB, 0n, [], undefined, { epoch: 1n, rootEpoch: 1n });
    for (const path of ["replay", "import"] as const) {
      const engine = new FieldEngine(0n);
      engine.import(frame(ALICE, 0n, []).slice().buffer, "doc");
      const run = () =>
        path === "replay"
          ? engine.replay(foreign.slice().buffer)
          : engine.import(foreign.slice().buffer, "doc");
      expect(refusal(run), path).toBe("foreignEpoch");
      expect(placed(engine), path).toEqual([`${ALICE}:0`]);
    }
  });
});

/**
 * A fold carries the stored clock over the tail it appends, and the next read restores that
 * clock beside the folded frames instead of replaying them. A tail group's cut must then be what
 * the closure law joins: a push standing on it is placed, and one omitting its ancestor refused.
 */
describe("a clock extended over a folded tail", () => {
  test("certifies a push whose heaviest head is a tail group from the restored clock", () => {
    const CAROL = "000000000000000000000000000000c3";
    const DAVE = "000000000000000000000000000000d4";
    const a0 = Frame.decode(frame(ALICE, 0n, []));
    const b0 = Frame.decode(frame(BOB, 0n, [{ actorId: ALICE, counter: 0n, height: 1n }]));
    const checkpointed = new FieldEngine(0n);
    for (const each of [a0, b0]) checkpointed.import(each.bytes.slice().buffer, "doc");
    const stored = checkpointed.exportClock();
    const tail = Frame.decode(
      frame(CAROL, 0n, [
        { actorId: ALICE, counter: 0n, height: 1n },
        { actorId: BOB, counter: 0n, height: 2n },
      ]),
    );
    const clock = Clock.extend(stored, [
      { group: tail.group, epoch: tail.epoch, root: tail.root, context: tail.context },
    ]);
    if (clock === undefined) throw new Error("the stored clock withholds nothing");
    checkpointed.import(tail.bytes.slice().buffer, "doc");
    const folded = checkpointed.snapshot();
    if (folded === null) throw new Error("the fold fits one checkpoint");

    const leaves = [
      { actorId: ALICE, counter: 0n, height: 1n },
      { actorId: BOB, counter: 0n, height: 2n },
      { actorId: CAROL, counter: 0n, height: 3n },
    ];
    const restored = () => {
      const engine = new FieldEngine(0n);
      engine.importCheckpoint(folded.slice().buffer, clock);
      return engine;
    };
    const standing = Frame.decode(frame(DAVE, 0n, leaves));
    expect(restored().admit("doc", [standing])).toMatchObject({
      placed: [{ groupId: standing.group.id, height: 4n }],
    });
    const omitting = Frame.decode(frame(DAVE, 0n, [{ actorId: CAROL, counter: 0n, height: 3n }]));
    expect(restored().admit("doc", [omitting])).toEqual({ refused: "contextMismatch" });
  });
});

describe("a re-offered group beside its successor", () => {
  test("certifies the successor from the held group's stored cut", async () => {
    const ctx = forged<MutationCtx>(commitContext(database({})));
    const field = await new Fields<MutationCtx>(ctx).create(
      { table: "documents", rowId: "documents:1", field: "body" },
      "doc",
      0,
    );
    const effects = new Effects<MutationCtx>(ctx);
    const a0 = Frame.decode(frame(ALICE, 0n, []));
    const a1 = Frame.decode(frame(ALICE, 1n, [{ actorId: ALICE, counter: 0n, height: 1n }]));
    const a2 = Frame.decode(frame(ALICE, 2n, [{ actorId: ALICE, counter: 1n, height: 2n }]));
    for (const each of [a0, a1]) {
      const judged = new Admission(await Rows.open(ctx, field, [each]), "map").judge(
        [each],
        new Set(),
      );
      if (!("placed" in judged)) throw new Error("the history was not placed");
      await effects.append(field, `effect:${each.group.id}`, judged.placed);
    }
    const judged = new Admission(await Rows.open(ctx, field, [a1, a2]), "map").judge(
      [a1, a2],
      new Set(),
    );
    expect(judged).toMatchObject({ placed: [{ groupId: a2.group.id, height: 3n }] });
  });
});
