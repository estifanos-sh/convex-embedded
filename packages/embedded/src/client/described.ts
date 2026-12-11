import { EmbeddedUnsupportedError } from "../lib/error";
import { record } from "../lib/record";
import { LOCAL_FUNCTION_PREFIX } from "../local/registration";
import type { FunctionPlacement, FunctionReference } from "./functions";
import { functionName } from "./service";
import type { Placed } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Placed} */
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

  /** {@link Placed} */
  get local(): boolean {
    return [...this.placements.values()].some((placement) => placement === "local");
  }

  /** {@link Placed} */
  has(name: string): boolean {
    return this.placements.has(Functions.named(name));
  }

  /** {@link Placed} */
  hosted(name: string): boolean {
    return !name.startsWith(LOCAL_FUNCTION_PREFIX) && !this.has(name);
  }

  /** {@link Placed} */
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

  /** {@link Placed} */
  placement(name: string): FunctionPlacement | undefined {
    return this.placements.get(Functions.named(name));
  }

  private static named(name: string): string {
    return name.endsWith(":default") ? name.slice(0, -8) : name;
  }

  /** {@link Placed} */
  static address(ref: FunctionReference): string {
    const path = Functions.path(ref);
    if (path !== null)
      throw new EmbeddedUnsupportedError(`Unsupported component function reference: ${path}`);
    return functionName(ref);
  }

  // docs/spec/runtime/client.yaml, Placed
  static path(ref: FunctionReference): string | null {
    if (typeof ref !== "object") return null;
    const value: unknown = Reflect.get(ref, TO_REFERENCE_PATH);
    return typeof value === "string" ? value : null;
  }
}

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");
