import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { FOLD_OPERATIONS } from "../../src/component/merge/field";
import { BUCKETS, drop, encoder, equivalent, KINDS, unfolded, Workload } from "../testkit/fold";
import { Host, type Address, type FoldWrite } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

test("a push schedules a fold before one writer's tail reaches the fold budget", async () => {
  await hegel.testAsync(async (tc) => {
    const at: Address = { table: "projects", rowId: "projects:trigger", field: "board" };
    const host = new Host();
    const board = new Workload(at, "map");
    await board.open(host);
    const groups = tc.draw(gs.integers({ minValue: 1, maxValue: 96 }));
    for (let group = 0; group < groups; group += 1) {
      const size = tc.draw(gs.integers({ minValue: 1, maxValue: 160 }));
      const offset = tc.draw(gs.integers({ minValue: 0, maxValue: 4_000 }));
      await board.writer.push(host, () =>
        Array.from({ length: size }, (_, index) => ({
          type: "mapAssign",
          address: board.containers[(offset + index) % BUCKETS] ?? null,
          key: encoder.encode(`t${offset + index}`),
          value: { kind: "string", value: `v${group}` },
        })),
      );
    }
    await host.folds();
    expect(await host.failed()).toEqual([]);
    expect(await unfolded(host, at)).toBeLessThan(FOLD_OPERATIONS);
    await equivalent(host, at);
  }, settings(6));
});

/** A host whose every push reaches `reference` too, so the two hold one log. */
class Twin extends Host {
  constructor(readonly reference: Host) {
    super();
  }

  override async push(...args: Parameters<Host["push"]>) {
    await this.reference.push(...args);
    return await super.push(...args);
  }
}

/** The arena's published root, without the build that wrote it, and what it reads. */
function whole(arena: Awaited<ReturnType<Host["arena"]>>) {
  const root = arena.root;
  if (root === undefined || !("build" in root)) throw new Error("arena missing");
  const { groups, values, causal, count } = root;
  return { groups, values, causal, count, observations: arena.values };
}

test.each(KINDS)(
  "a %s fold or rebuild killed before its commit leaves the whole root it stood on, and resuming reaches the uninterrupted one",
  async (kind) => {
    vi.useFakeTimers();
    await hegel.testAsync(async (tc) => {
      const at: Address = { table: "projects", rowId: `projects:killed-${kind}`, field: "board" };
      const reference = new Host();
      const host = new Twin(reference);
      const workload = new Workload(at, kind);
      // A tree places half its entries, and every bucket must hold one for the tail to edit.
      await workload.seed(host, tc.draw(gs.integers({ minValue: 2 * BUCKETS, maxValue: 1_600 })));
      const tail = tc.draw(
        gs.integers({ minValue: 2 * FOLD_OPERATIONS, maxValue: 4 * FOLD_OPERATIONS }),
      );
      // A group carries at most 256 operations.
      const groups = tc.draw(gs.integers({ minValue: Math.ceil(tail / 256), maxValue: 32 }));
      await workload.tail(host, tc, tail, groups);
      await reference.fold(at);
      const uninterrupted = whole(await reference.arena(at));

      const cuts = { fold: 0, build: 0 };
      const survives = async (execution: "fold" | "build") => {
        const before = await host.arena(at);
        const due = await host.kill(at, execution);
        expect(await host.arena(at)).toEqual(before);
        if (due) cuts[execution] += 1;
        return due;
      };
      while (await survives("fold")) {
        await equivalent(host, at, workload.writer.kind);
        await host.fold(at, 0, 1);
      }
      expect(whole(await host.arena(at))).toEqual(uninterrupted);
      await equivalent(host, at, workload.writer.kind);

      await drop(host, at);
      while (await survives("build")) await host.rebuild(at, 1);
      expect(whole(await host.arena(at))).toEqual(uninterrupted);
      expect(cuts.fold).toBeGreaterThan(0);
      expect(cuts.build).toBeGreaterThan(0);
      console.log(JSON.stringify({ kind, cuts }));
    }, settings(3));
    vi.useRealTimers();
  },
);

/**
 * A fold write whose response was lost is delivered again with the same arguments, right after
 * it committed or after the next one did: the replay changes nothing (no checkpoint, arena page,
 * blob, build marker or scheduled fold), and the field folds on to the root it reaches running
 * each write once. A rebuild that published is delivered once more and changes nothing either.
 */
test.each(KINDS)(
  "a %s fold write or rebuild step delivered again after it committed changes nothing",
  async (kind) => {
    // Scheduled folds run only when the law runs them, so each snapshot is the law's alone.
    vi.useFakeTimers();
    await hegel.testAsync(async (tc) => {
      const at: Address = { table: "projects", rowId: `projects:replayed-${kind}`, field: "board" };
      const reference = new Host();
      const host = new Twin(reference);
      const workload = new Workload(at, kind);
      await workload.seed(host, tc.draw(gs.integers({ minValue: 2 * BUCKETS, maxValue: 320 })));
      const tail = tc.draw(
        gs.integers({ minValue: 2 * FOLD_OPERATIONS, maxValue: (5 * FOLD_OPERATIONS) / 2 }),
      );
      // A group carries at most 256 operations.
      const groups = tc.draw(gs.integers({ minValue: Math.ceil(tail / 256), maxValue: 24 }));
      await workload.tail(host, tc, tail, groups);
      await reference.fold(at);
      const uninterrupted = whole(await reference.arena(at));

      const delivered: FoldWrite[] = [];
      let lates = 0;
      for (let args = await host.next(at); args !== undefined; args = await host.next(at)) {
        expect(await host.write(args)).toBe(true);
        delivered.push(args);
        const committed = await host.tables();
        const late = delivered.length > 1 && tc.draw(gs.booleans());
        if (late) lates += 1;
        const replayed = delivered.at(late ? -2 : -1);
        if (replayed !== undefined)
          expect(await host.write(replayed), "a replay writes").toBe(false);
        expect(await host.tables(), `fold ${delivered.length} replayed`).toEqual(committed);
      }
      expect(delivered.length).toBeGreaterThan(0);
      expect(whole(await host.arena(at))).toEqual(uninterrupted);
      await equivalent(host, at, workload.writer.kind);

      await drop(host, at);
      expect((await host.rebuild(at)).length).toBeGreaterThan(0);
      const published = await host.tables();
      await host.step(at);
      expect(await host.tables()).toEqual(published);
      expect(whole(await host.arena(at))).toEqual(uninterrupted);
      console.log(JSON.stringify({ kind, folds: delivered.length, lates }));
    }, settings(3));
    vi.useRealTimers();
  },
);
