import { Effect } from "../context/port";
import type { Globals } from "./globals";
import { Uncatchable } from "./uncatchable";

/**
 * `setTimeout`, `setInterval`, `clearTimeout` and `clearInterval` (`udf-runtime/src/02_timers.ts`):
 * a timer sleeps through the port's `Effect.sleep` until the wall-clock time it wakes at, then
 * runs its handler if it was not cleared. Ids count up and are never reused. A query or mutation
 * may start a timer, but its sleep rejects, which fails the function as Convex's does.
 */
export class Timers {
  private readonly active = new Map<unknown, number>();
  private next = 1;
  /** The engine's `Date`, whose instance made bare reads the run's wall clock. */
  private readonly date = Date;

  private readonly uncatchable: Uncatchable;

  constructor(readonly globals: Globals) {
    this.uncatchable = new Uncatchable(globals.engine.natives.run);
  }

  install(): void {
    // Each is named by its key: the bundler renames a local that shadows a global it reads.
    Object.assign(globalThis, {
      setTimeout: (handler: unknown, timeoutMs: unknown, ...args: unknown[]): number =>
        this.start("setTimeout", handler, timeoutMs, args, false, undefined),
      setInterval: (handler: unknown, timeoutMs: unknown, ...args: unknown[]): number =>
        this.start("setInterval", handler, timeoutMs, args, true, undefined),
      clearTimeout: (id: unknown): void => {
        this.active.delete(id);
      },
      clearInterval: (id: unknown): void => {
        this.active.delete(id);
      },
    });
  }

  private start(
    name: string,
    handler: unknown,
    timeoutMs: unknown,
    args: unknown[],
    repeat: boolean,
    previous: number | undefined,
  ): number {
    if (typeof handler === "string") this.uncatchable.unimplemented("code string argument", name);
    const id = previous ?? this.next++;
    let delay = timeoutMs ? Number(timeoutMs) : 0;
    if (delay < 0) delay = 0;
    const task = (): void => {
      if (!this.active.has(id)) return;
      if (typeof handler !== "function") throw new TypeError("handler is not a function");
      Reflect.apply(handler, undefined, args);
      if (!this.active.has(id)) return;
      if (repeat) {
        this.start(name, handler, delay, args, true, id);
      } else {
        this.active.delete(id);
      }
    };
    const now = new this.date().getTime();
    this.active.set(id, now + delay);
    void this.sleep(name, delay, now).then(task);
    return id;
  }

  /** Convex's `sleep` async op: the wake time is whole milliseconds past `now`, as its `u64`. */
  private async sleep(name: string, delay: number, now: number): Promise<unknown> {
    if (this.globals.engine.natives.run.kind() !== "action") {
      throw new Error(
        `Can't use ${name} in queries and mutations. Please consider using an action. See https://docs.convex.dev/functions/actions for more details.`,
      );
    }
    if (this.globals.engine.natives.run.importing()) {
      throw new Error(`${name} unsupported at import time`);
    }
    const millis = Number.isNaN(delay) ? 0 : Math.trunc(delay);
    return await this.globals.port.effect(Effect.sleep, { until: now + millis });
  }
}
