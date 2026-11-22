import { EmbeddedUnsupportedError } from "../lib/error";
import { record } from "../lib/record";
import { LOCAL_FUNCTION_PREFIX } from "../local/registration";
import type { FunctionPlacement, FunctionReference } from "./functions";
import { functionName } from "./service";
import type { Call } from "../../../../docs/spec/fields/sealed.yaml";

/**
 * The application's functions as the core's engine holds them (`__script.describe`): where each
 * runs, and which arguments each replicated mutation seals.
 */
export class Functions {
  private readonly placements = new Map<string, FunctionPlacement>();
  private readonly seals = new Map<string, readonly string[]>();

  constructor(described: readonly unknown[]) {
    for (const item of described) {
      const fields = record(item);
      const name = fields?.name;
      const kind = fields?.kind;
      if (fields === undefined || typeof name !== "string") continue;
      if (kind !== "query" && kind !== "mutation" && kind !== "action") continue;
      this.placements.set(name, fields.placement === "local" ? "local" : "replicated");
      const sealed = record(fields.sealed);
      if (sealed !== undefined) this.seals.set(name, Object.keys(sealed));
    }
  }

  /** The arguments the function `name` calls declares `e.sealed` ({@link Call}). */
  sealed(name: string): readonly string[] {
    return this.seals.get(Functions.named(name)) ?? [];
  }

  /** Whether the pack holds a device-only function. */
  get local(): boolean {
    return [...this.placements.values()].some((placement) => placement === "local");
  }

  /** Whether the pack registers the function `name` calls. */
  has(name: string): boolean {
    return this.placements.has(Functions.named(name));
  }

  /** Whether `name` is not the device's: the deployment runs it, or the core refuses it (`Handlers::absent`). */
  hosted(name: string): boolean {
    return !name.startsWith(LOCAL_FUNCTION_PREFIX) && !this.has(name);
  }

  /** The functions a build's manifest places on the device, named as its pack registers them. */
  static decode(manifest: unknown): Functions | undefined {
    const modules = record(manifest);
    if (modules === undefined) return undefined;
    const described: unknown[] = [];
    for (const [moduleId, exported] of Object.entries(modules)) {
      const registrations = record(exported);
      if (registrations === undefined) return undefined;
      for (const [name, registration] of Object.entries(registrations)) {
        const fields = record(registration);
        if (fields?.placement !== "replicated") continue;
        described.push({
          kind: fields.kind,
          name: name === "default" ? moduleId : `${moduleId}:${name}`,
        });
      }
    }
    return new Functions(described);
  }

  /** Where the pack runs the function `name`, as the core's registry places it, if it registers it. */
  placement(name: string): FunctionPlacement | undefined {
    return this.placements.get(Functions.named(name));
  }

  private static named(name: string): string {
    return name.endsWith(":default") ? name.slice(0, -8) : name;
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
