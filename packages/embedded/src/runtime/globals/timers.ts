import { Effect } from "../context/port";
import type { Globals } from "./globals";
import { Uncatchable } from "./uncatchable";
import type { Timed } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Timed} */
export class Timers {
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
        this.clear(id);
      },
      clearInterval: (id: unknown): void => {
        this.clear(id);
      },
    });
  }

  /** {@link Timed} */
  private clear(id: unknown): void {
    if (typeof id === "number") this.globals.engine.natives.run.release(id);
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
    const run = this.globals.engine.natives.run;
    const task = (): void => {
      if (!repeat) run.release(id);
      try {
        if (typeof handler !== "function") throw new TypeError("handler is not a function");
        Reflect.apply(handler, undefined, args);
      } catch (error) {
        run.release(id);
        throw error;
      }
      if (repeat && run.held(id) !== undefined) this.start(name, handler, delay, args, true, id);
    };
    const now = new this.date().getTime();
    run.hold(id, task);
    void this.sleep(name, delay, now).then(
      () => run.held(id)?.(),
      (error: unknown) => {
        run.release(id);
        throw error;
      },
    );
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
