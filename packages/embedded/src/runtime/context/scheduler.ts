import { required } from "./expression";
import { checked } from "./values";
import { Effect, Op, type Port } from "./port";

/**
 * `ctx.scheduler` as Convex's `setupMutationScheduler` and `setupActionScheduler` build it
 * (`convex/server/impl/scheduler_impl.ts`, convex 1.51, Apache-2.0): a mutation schedules as one
 * of its writes, an action as an effect it awaits. A handler receives `surface()`, a plain
 * object of functions, as Convex's `ctx.scheduler` is.
 */
export class Scheduler {
  constructor(
    private readonly port: Port,
    private readonly action: boolean,
  ) {}

  /** The functions a surface holds, made once: a run's `ctx.scheduler` is a new object of them. */
  private readonly calls = {
    runAfter: (delayMs: unknown, reference: unknown, args?: unknown) =>
      this.runAfter(delayMs, reference, args),
    runAt: (when: unknown, reference: unknown, args?: unknown) => this.runAt(when, reference, args),
    cancel: (id: unknown) => this.cancel(id),
  };

  surface(): Record<string, unknown> {
    const { runAfter, runAt, cancel } = this.calls;
    return { runAfter, runAt, cancel };
  }

  async runAfter(delayMs: unknown, reference: unknown, args?: unknown): Promise<unknown> {
    if (typeof delayMs !== "number") throw new Error("`delayMs` must be a number");
    if (!Number.isFinite(delayMs)) throw new Error("`delayMs` must be a finite number");
    if (delayMs < 0) throw new Error("`delayMs` must be non-negative");
    const parsed = argsOf(args);
    const job = { ...address(reference), ts: (Date.now() + delayMs) / 1000, args: parsed };
    return await this.schedule(job);
  }

  async runAt(when: unknown, reference: unknown, args?: unknown): Promise<unknown> {
    let ts: number;
    if (when instanceof Date) ts = when.valueOf() / 1000;
    else if (typeof when === "number") ts = when / 1000;
    else throw new Error("The invoke time must a Date or a timestamp");
    return await this.schedule({ ...address(reference), ts, args: argsOf(args) });
  }

  async cancel(id: unknown): Promise<void> {
    required(id, 1, "cancel", "id");
    if (this.action) await this.port.effect(Effect.cancel, { id });
    else await this.port.write(Op.cancel, { id });
  }

  /** Refused as Convex's `convexToJson(functionArgs)` refuses arguments that are no Convex value. */
  private async schedule(job: { ts: number; args: unknown }): Promise<unknown> {
    return await checked(job.args, () =>
      this.action ? this.port.effect(Effect.schedule, job) : this.port.write(Op.schedule, job),
    );
  }
}

const FUNCTION_NAME = Symbol.for("functionName");
const REFERENCE_PATH = Symbol.for("toReferencePath");

/**
 * Where a function reference points, as Convex's `getFunctionAddress` says it: a path at `name`,
 * a component function's handle at `functionHandle`, or a component reference at `reference`.
 */
export function address(reference: unknown): Record<string, unknown> {
  if (typeof reference === "string") {
    return reference.startsWith("function://")
      ? { functionHandle: reference }
      : { name: reference };
  }
  if ((typeof reference === "object" || typeof reference === "function") && reference !== null) {
    const name: unknown = Reflect.get(reference, FUNCTION_NAME);
    if (name !== undefined) return { name };
    const path: unknown = Reflect.get(reference, REFERENCE_PATH);
    if (path !== undefined && path !== null) return { reference: path };
  }
  throw new Error(`${String(reference)} is not a functionReference`);
}

/** Convex's `parseArgs`: a call's arguments are an object, `{}` when left out. */
export function argsOf(args: unknown): unknown {
  if (args === undefined) return {};
  if (
    typeof args !== "object" ||
    args === null ||
    Array.isArray(args) ||
    (Object.getPrototypeOf(args) !== Object.prototype && Object.getPrototypeOf(args) !== null)
  ) {
    throw new Error(
      `The arguments to a Convex function must be an object. Received: ${String(args)}`,
    );
  }
  return args;
}
