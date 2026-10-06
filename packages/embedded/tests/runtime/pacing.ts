import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, describe, expect, test, vi } from "vitest";

import { Leader } from "../../src/browser/coordinator/leader";
import { BundleIdentity } from "../../src/browser/identity";
import type { NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import type { StoreSchema } from "../../src/storage/types";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath, withRemote, workerPage } from "../testkit/runtime";
import { Scaling } from "../testkit/scaling";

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

/**
 * The largest step the store's maintenance asks for: a sixteenth of its 8 MiB backlog, in frames
 * of 2 KiB.
 */
const STEP_FRAMES = 256;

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
 * A store led by a real `Leader`, whose recovery runs the steps the store's maintenance asks for
 * behind each local commit: the binding's calls are counted, and timers are faked so any timer
 * pacing held would show.
 */
async function led(
  width: number,
  lag = 0,
): Promise<{ calls: Calls; writer: Writer; steps: Step[] }> {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
  const native = await openNativeStore(nativeModule().Store, temporaryPath("pacing"));
  opened.push(native);
  const calls = new Calls();
  const store = new Store(calls.wrap(native.binding));
  await store.setup(schema);
  const { maintenance } = store;
  // A store thread slow by `lag` event-loop turns a job: pacing waits on answers, never on turns.
  const slow = async <T>(answer: Promise<T>): Promise<T> => {
    const answered = await answer;
    for (let turn = 0; turn < lag; turn += 1) await new Promise((resolve) => setImmediate(resolve));
    return answered;
  };
  const worker = withRemote({
    page: workerPage(),
    store: {
      wal: store.wal,
      maintenance: {
        step: (frames: number) => slow(maintenance.step(frames)),
        wake: (reason: Parameters<typeof maintenance.wake>[0]) => slow(maintenance.wake(reason)),
        due: () => maintenance.due(),
      },
    },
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
 * The maintenance behind each local commit costs it one demand read, holds no timer, and runs as
 * store jobs of at most the machine's largest step; however many commits are held, an idle wake
 * drains what the commits left, and then the machine asks for nothing.
 */
describe("the maintenance behind each local commit", () => {
  test("a commit reads one demand and its steps hold no timer, whatever the commits held, as it scales", async () => {
    const scaling = new Scaling([Scaling.constant("held", 40, 60)]);
    await hegel.testAsync(async (tc) => {
      const width = tc.draw(gs.integers({ minValue: 16, maxValue: 1_024 }));
      await scaling.check(tc, async (shape) => {
        const { calls, writer, steps } = await led(width);
        for (let at = 0; at < (shape["held"] ?? 0); at += 1) await writer.commit();
        await settle();
        calls.counts.clear();
        await writer.commit();
        await settle();
        expect(calls.tally()["maintenance.due"]).toBe(1);
        // A step stops once past its budget, so it may finish the note it was folding.
        const most = STEP_FRAMES + Math.ceil(width / 2_048) + 1;
        expect(steps.every((step) => step.frames <= most)).toBe(true);
        expect(vi.getTimerCount(), "pacing holds no timer between commits").toBe(0);
        return { due: calls.tally()["maintenance.due"] ?? 0, timers: vi.getTimerCount() };
      });
    }, settings(3));
  });

  test("an idle wake drains what the commits left, in bounded steps, as it scales", async () => {
    await hegel.testAsync(async (tc) => {
      const width = tc.draw(gs.integers({ minValue: 2_048, maxValue: 8_192 }));
      const lag = tc.draw(gs.integers({ minValue: 0, maxValue: 16 }));
      // A step stops once past its budget, so it may finish the note it was folding.
      const most = STEP_FRAMES + Math.ceil(width / 2_048) + 1;
      // A drain of few commits may need no step at all, and one of many a step of any size up to
      // the machine's largest: the step never grows past that, whatever the commits held.
      const scaling = new Scaling([Scaling.constant("held", 40, 60)], { slack: { largest: most } });
      await scaling.check(tc, async (shape) => {
        const { writer, steps } = await led(width, lag);
        for (let at = 0; at < (shape["held"] ?? 0); at += 1) await writer.commit();
        await settle();
        writer.worker.recovery?.changed();
        // The run holds the WAL lane until its last idle wake answers nothing.
        await until(() => writer.worker.recovery?.state.kind === "idle");
        const largest = Math.max(0, ...steps.map((step) => step.frames));
        expect(largest).toBeLessThanOrEqual(most);
        expect(await writer.store.maintenance.wake("idle"), "work left after the drain").toBe(0);
        expect(vi.getTimerCount()).toBe(0);
        return { largest };
      });
    }, settings(2));
  });
});
