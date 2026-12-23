import { required } from "./expression";
import type { JSONValue } from "convex/values";

import { argsOf, argued, captured } from "./values";
import { Effect, Op, type Port } from "./port";
import type { Serial } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Checked, Surfaced } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Surfaced} */
export class Scheduler {
  constructor(
    private readonly port: Port,
    private readonly action: boolean,
  ) {}

  /** {@link Surfaced} */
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
    const delay = delayed(delayMs);
    const given = argsOf(args);
    return await this.schedule({
      ...address(reference),
      ts: (Date.now() + delay) / 1000,
      args: captured(given),
    });
  }

  async runAt(when: unknown, reference: unknown, args?: unknown): Promise<unknown> {
    const ts = due(when) / 1000;
    const where = address(reference);
    return await this.schedule({ ...where, ts, args: captured(argsOf(args)) });
  }

  async cancel(id: unknown): Promise<void> {
    required(id, 1, "cancel", "id");
    if (this.action) await this.port.effect(Effect.cancel, { id: captured(id) });
    else await this.port.write(Op.cancel, { id: captured(id) });
  }

  /** {@link Checked} */
  private async schedule(job: { [key: string]: JSONValue; ts: number }): Promise<unknown> {
    return await (this.action
      ? this.port.effect(Effect.schedule, job)
      : this.port.write(Op.schedule, job));
  }
}

/** {@link Surfaced} */
export function delayed(delayMs: unknown): number {
  if (typeof delayMs !== "number") throw new Error("`delayMs` must be a number");
  if (!Number.isFinite(delayMs)) throw new Error("`delayMs` must be a finite number");
  if (delayMs < 0) throw new Error("`delayMs` must be non-negative");
  return delayMs;
}

/** {@link Surfaced} */
export function due(when: unknown): number {
  if (when instanceof Date) return when.valueOf();
  if (typeof when === "number") return when;
  throw new Error("The invoke time must a Date or a timestamp");
}

/** {@link Serial} */
export function handed<Target, Rest extends readonly unknown[]>(
  reference: Target,
  rest: Rest,
): [Target, ...Rest];
export function handed(reference: unknown, rest: readonly unknown[]): unknown[] {
  const target = pinned(reference);
  return rest.length === 0 ? [target] : [target, argued(rest[0])];
}

/** {@link Serial} */
export function pinned<Target>(reference: Target): Target;
export function pinned(reference: unknown): unknown {
  const where = address(reference);
  if (typeof reference === "string") return reference;
  return "name" in where ? { [FUNCTION_NAME]: where.name } : { [REFERENCE_PATH]: where.reference };
}

const FUNCTION_NAME = Symbol.for("functionName");
const REFERENCE_PATH = Symbol.for("toReferencePath");

/** {@link Surfaced} */
export function address(reference: unknown): Record<string, JSONValue> {
  if (typeof reference === "string") {
    return reference.startsWith("function://")
      ? { functionHandle: reference }
      : { name: reference };
  }
  const target = Object(reference);
  if (Reflect.get(target, FUNCTION_NAME))
    return { name: captured(Reflect.get(target, FUNCTION_NAME)) };
  const path: unknown = Reflect.get(target, REFERENCE_PATH);
  if (path) return { reference: captured(path) };
  throw new Error(`${String(reference)} is not a functionReference`);
}
