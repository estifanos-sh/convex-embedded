import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, describe, expect, test, vi } from "vitest";

import { Leader } from "../../src/browser/coordinator/leader";
import { WAL_WRITE_STEP_FRAMES } from "../../src/browser/recovery";
import { BundleIdentity } from "../../src/browser/identity";
import type { NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import type { StoreSchema } from "../../src/storage/types";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath, withRemote, workerPage } from "../testkit/runtime";

const schema: StoreSchema = {
  hash: "7".repeat(64),
  tables: [{ name: "notes", placement: "replicated", columns: [], indexes: [] }],
};

/** Every call into the binding, by receiver path, through any nesting of receivers. */
class Calls {
  readonly counts = new Map<string, number>();

  wrap<T extends object>(target: T, path = ""): T {
    return new Proxy(target, {
      get: (object, key, receiver) => {
        const value: unknown = Reflect.get(object, key, receiver);
        if (typeof key === "symbol") return value;
        const at = path === "" ? key : `${path}.${key}`;
        if (typeof value === "function") {
          return (...args: unknown[]) => {
            this.counts.set(at, (this.counts.get(at) ?? 0) + 1);
            return Reflect.apply(value, object, args);
          };
        }
        return typeof value === "object" && value !== null ? this.wrap(value, at) : value;
      },
    });
  }

  tally(): Record<string, number> {
    return Object.fromEntries([...this.counts].filter(([path]) => !path.startsWith("schedule.")));
  }
}

/** One bounded checkpoint step, as its `store.checkpoint` span reports it. */
interface Step {
  readonly frames: number;
  readonly remaining: number;
}

const opened: Store<NativeStore>[] = [];
const leaders: Leader[] = [];

afterEach(async () => {
  vi.useRealTimers();
  for (const leader of leaders.splice(0)) await leader.close().catch(() => undefined);
  for (const store of opened.splice(0)) await store.close();
});

/** A note of `width` bytes, committed through the worker trace as the runner commits. */
class Writer {
  #written = 0;

  constructor(
    readonly store: Store,
    readonly worker: ReturnType<typeof withRemote>,
    readonly width: number,
  ) {}

  async commit(): Promise<void> {
    const id = `notes|${String((this.#written += 1)).padStart(32, "0")}`;
    await this.worker.trace.commit({ writes: 1, deletes: 0 }, () =>
      this.store.commit({
        deletes: [],
        docWrites: [
          {
            table: "notes",
            id,
            data: { body: "n".repeat(this.width) },
            cols: {},
            creationTime: this.#written,
          },
        ],
        freshIds: [{ table: "notes", id }],
      }),
    );
  }
}

/**
 * A store led by a real `Leader`, whose recovery paces the WAL behind each local commit: the
 * binding's calls are counted, and the timers that would checkpoint an idle log never fire, so a
 * checkpoint step runs only when a commit hands it its turn.
 */
async function led(width: number): Promise<{ calls: Calls; writer: Writer; steps: Step[] }> {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
  const native = await openNativeStore(nativeModule().Store, temporaryPath("pacing"));
  opened.push(native);
  const calls = new Calls();
  const store = new Store(calls.wrap(native.binding));
  await store.setup(schema);
  const worker = withRemote({
    page: workerPage(),
    store: { wal: store.wal, maintenance: store.maintenance },
  });
  const steps: Step[] = [];
  worker.trace.subscribe((span) => {
    if (span.name !== "store.checkpoint" || span.end === undefined) return;
    const { frames, remaining } = span.attributes;
    if (typeof frames === "number" && typeof remaining === "number") {
      steps.push({ frames, remaining });
    }
  });
  const leader = new Leader(
    worker,
    { fence: "1", leaderId: "owner" },
    {
      identity: new BundleIdentity("modules", "schema").runtime("pacing"),
      storagePath: "pacing.db",
    },
    () => undefined,
  );
  leaders.push(leader);
  return { calls, writer: new Writer(store, worker, width), steps };
}

/** Lets every store job a commit queued, and the step it handed a turn to, finish. */
async function settle(): Promise<void> {
  for (let turn = 0; turn < 8; turn += 1) await new Promise((resolve) => setImmediate(resolve));
}

/** Turns the event loop until `done` holds; the store's jobs answer from their own thread. */
async function until(done: () => boolean): Promise<void> {
  for (let turn = 0; !done(); turn += 1) {
    if (turn > 100_000) throw new Error("the checkpoint step never finished");
    await new Promise((resolve) => setImmediate(resolve));
  }
}

/**
 * The WAL's pacing costs each local commit the same, whatever the log holds: one demand read,
 * and while a checkpoint drains, at most one bounded step of it. A drain of ten times the log
 * takes about ten times the steps, each its bounded share.
 */
describe("the WAL pacing behind each local commit", () => {
  test("a commit's pacing reads one demand beside 1x and 10x commits held", async () => {
    await hegel.testAsync(async (tc) => {
      const width = tc.draw(gs.integers({ minValue: 16, maxValue: 1_024 }));
      const measured = async (held: number) => {
        const { calls, writer, steps } = await led(width);
        for (let at = 0; at < held; at += 1) await writer.commit();
        await settle();
        calls.counts.clear();
        await writer.commit();
        await settle();
        // A step stops once past its budget, so it may finish the note it was folding.
        const most = WAL_WRITE_STEP_FRAMES + Math.ceil(width / 2_048) + 1;
        expect(steps.every((step) => step.frames <= most)).toBe(true);
        return calls.tally();
      };
      const one = await measured(40);
      const ten = await measured(400);
      expect(one["maintenance.due"]).toBe(1);
      expect(ten).toEqual(one);
    }, settings(3));
  });

  test("a drain of 1x and 10x the log takes a bounded step per commit", async () => {
    await hegel.testAsync(async (tc) => {
      const width = tc.draw(gs.integers({ minValue: 2_048, maxValue: 8_192 }));
      const measured = async (held: number) => {
        const { calls, writer, steps } = await led(width);
        for (let at = 0; at < held; at += 1) await writer.commit();
        await settle();
        writer.worker.recovery?.changed(true);
        await until(() => steps.length === 1);
        const perCommit: Record<string, number>[] = [];
        while ((steps.at(-1)?.remaining ?? 0) > 0) {
          expect(perCommit.length).toBeLessThan(10 * held);
          calls.counts.clear();
          await writer.commit();
          await until(() => steps.length === perCommit.length + 2);
          await settle();
          perCommit.push(calls.tally());
        }
        return { steps: [...steps], perCommit };
      };
      const one = await measured(40);
      const ten = await measured(400);
      for (const { steps, perCommit } of [one, ten]) {
        expect(steps.length).toBe(perCommit.length + 1);
        // A step stops once past its budget, so it may finish the note it was folding.
        const most = WAL_WRITE_STEP_FRAMES + Math.ceil(width / 2_048) + 1;
        expect(steps.every((step) => step.frames <= most)).toBe(true);
        for (const tally of perCommit) expect(tally["maintenance.step"]).toBe(1);
      }
      const frames = (steps: readonly Step[]) => steps.reduce((sum, step) => sum + step.frames, 0);
      // Commits pay their share of the work as they land, so a drain does what they left, never
      // more steps than its frames call for.
      expect(frames(one.steps)).toBeGreaterThan(0);
      expect(ten.steps.length).toBeLessThanOrEqual(
        Math.ceil(frames(ten.steps) / WAL_WRITE_STEP_FRAMES) + 1,
      );
      expect(ten.steps.length).toBeLessThanOrEqual(one.steps.length * 10 + 1);
    }, settings(2));
  });
});
