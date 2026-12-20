import { Effect } from "../context/port";
import type { Globals } from "./globals";
import { Uncatchable } from "./uncatchable";
import type { Timed } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Timed} */
export class Timers {
  /** {@link Timed} */
  private readonly active = new Map<unknown, () => void>();
  private next = 1;
  /** {@link Timed} */
  private readonly date = Date;

  private readonly uncatchable: Uncatchable;

  constructor(readonly globals: Globals) {
    this.uncatchable = new Uncatchable(globals.engine.natives.run);
  }

  install(): void {
    // docs/spec/runtime/shim.yaml, Defined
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
    this.active.set(id, task);
    void this.sleep(name, delay, now).then(() => this.active.get(id)?.());
    return id;
  }

  /** {@link Timed} */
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
