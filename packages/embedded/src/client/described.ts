import { EmbeddedUnsupportedError } from "../lib/error";
import { record } from "../lib/record";
import type { FunctionPlacement, FunctionReference } from "./functions";
import { functionName } from "./service";

export type RuntimeFunctionManifest = Record<
  string,
  Record<
    string,
    {
      kind: "query" | "mutation" | "action";
      placement: "replicated" | "remote";
      visibility: "public" | "internal";
    }
  >
>;

/**
 * The application's functions as the core's engine holds them (`__script.describe`): where each
 * runs.
 */
export class Functions {
  private readonly placements = new Map<string, FunctionPlacement>();

  constructor(described: readonly unknown[]) {
    for (const item of described) {
      const fields = record(item);
      const name = fields?.name;
      const kind = fields?.kind;
      if (fields === undefined || typeof name !== "string") continue;
      if (kind !== "query" && kind !== "mutation" && kind !== "action") continue;
      this.placements.set(name, fields.placement === "local" ? "local" : "replicated");
    }
  }

  /** Whether the pack holds a device-only function. */
  get local(): boolean {
    return [...this.placements.values()].some((placement) => placement === "local");
  }

  /** Whether the pack registers the function `name` calls. */
  has(name: string): boolean {
    return this.placements.has(name.endsWith(":default") ? name.slice(0, -8) : name);
  }

  /** The name a reference calls; a component's function is not one the core runs. */
  static address(ref: FunctionReference): string {
    const path = Functions.path(ref);
    if (path !== null)
      throw new EmbeddedUnsupportedError(`Unsupported component function reference: ${path}`);
    return functionName(ref);
  }

  // Convex's component references are proxies that answer the symbol on read, not on `in`.
  static path(ref: FunctionReference): string | null {
    if (typeof ref !== "object") return null;
    const value: unknown = Reflect.get(ref, TO_REFERENCE_PATH);
    return typeof value === "string" ? value : null;
  }
}

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");
