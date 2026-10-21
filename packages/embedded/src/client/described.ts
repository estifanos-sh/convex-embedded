import type { ValidatorJSON } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedUnsupportedError } from "../lib/error";
import { record } from "../lib/record";
import { Walk } from "../schema/id";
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

/** One function of the application's pack, as the core describes it. */
export class Described {
  /** Where the declared arguments and return value carry ids, compiled once. */
  readonly walks: { readonly args: Walk; readonly returns: Walk };

  constructor(
    readonly name: string,
    readonly kind: "query" | "mutation" | "action",
    readonly visibility: "public" | "internal",
    readonly placement: FunctionPlacement,
    readonly argsJson: ValidatorJSON | undefined,
    readonly returnsJson: ValidatorJSON | undefined,
  ) {
    this.walks = { args: Walk.compile(argsJson), returns: Walk.compile(returnsJson) };
  }

  /** The JSON pointers at which the arguments carry ids, per the declared validator. */
  idPaths(args: Record<string, unknown>): string[] {
    const references = this.walks.args.references(args);
    return [...new Set(references.map((reference) => reference.path))].sort();
  }
}

/**
 * The application's functions as the core's engine holds them (`__script.describe`): where each
 * runs, and what it declares.
 */
export class Functions {
  private readonly described = new Map<string, Described>();

  constructor(described: readonly unknown[]) {
    for (const item of described) {
      const fields = record(item);
      const name = fields?.name;
      const kind = fields?.kind;
      if (fields === undefined || typeof name !== "string") continue;
      if (kind !== "query" && kind !== "mutation" && kind !== "action") continue;
      this.described.set(
        name,
        new Described(
          name,
          kind,
          fields.internal === true ? "internal" : "public",
          fields.placement === "local" ? "local" : "replicated",
          record(fields.args) === undefined ? undefined : (fields.args as ValidatorJSON),
          record(fields.returns) === undefined ? undefined : (fields.returns as ValidatorJSON),
        ),
      );
    }
  }

  /** Whether the pack holds a device-only function. */
  get local(): boolean {
    return [...this.described.values()].some((held) => held.placement === "local");
  }

  get(name: string): Described | undefined {
    return this.described.get(name.endsWith(":default") ? name.slice(0, -8) : name);
  }

  /** The name a reference calls; a component's function is not one the core runs. */
  static address(ref: FunctionReference): string {
    const path = Functions.path(ref);
    if (path !== null)
      throw new EmbeddedUnsupportedError(`Unsupported component function reference: ${path}`);
    return functionName(ref);
  }

  /** The reference's name for a message; a reference that has none is shown whole. */
  static describe(ref: FunctionReference): string {
    try {
      return functionName(ref);
    } catch {
      return JSON.stringify(ref);
    }
  }

  // Convex's component references are proxies that answer the symbol on read, not on `in`.
  static path(ref: FunctionReference): string | null {
    if (typeof ref !== "object") return null;
    const value: unknown = Reflect.get(ref, TO_REFERENCE_PATH);
    return typeof value === "string" ? value : null;
  }

  static split(fullName: string): [file: string, name: string] {
    const sep = fullName.indexOf(":");
    return sep < 0 ? [fullName, "default"] : [fullName.slice(0, sep), fullName.slice(sep + 1)];
  }

  /** A function the call names must be one the pack registers. */
  require(name: string): Described {
    const found = this.get(name);
    if (found === undefined)
      throw new EmbeddedInvalidArgumentError(`not a registered function: ${name}`);
    return found;
  }
}

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");
