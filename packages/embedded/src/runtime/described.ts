import type { ValidatorJSON } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedUnsupportedError } from "../lib/error";
import { record } from "../lib/record";
import { Walk } from "../schema/id";
import type { StoreBinding } from "../storage/binding";
import type { IdMapping } from "../storage/types";
import { owner } from "./doc";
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

type Blocked = readonly [table: string, id: string];

function hostedId(mapping: IdMapping | undefined): string | undefined {
  return mapping === undefined || mapping.mapping === "local" ? undefined : mapping.convexId;
}

// A local-only id blocks the whole value and is named in `blocked`; an absent field is dropped,
// which is what it means.
async function hostedValue(
  store: StoreBinding,
  value: unknown,
  blocked: Blocked[],
): Promise<unknown> {
  if (typeof value === "string") {
    const table = owner(value);
    const mapping = table === undefined ? undefined : await store.id.read(table, value);
    if (table === undefined || mapping === undefined) return value;
    const hosted = hostedId(mapping);
    if (hosted === undefined) blocked.push([table, value]);
    return hosted;
  }
  if (Array.isArray(value)) {
    const items = await Promise.all(value.map((item) => hostedValue(store, item, blocked)));
    return items.includes(undefined) ? undefined : items;
  }
  if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return value;
  const entries = await Promise.all(
    Object.entries(value)
      .filter(([, child]) => child !== undefined)
      .map(async ([key, child]) => [key, await hostedValue(store, child, blocked)] as const),
  );
  if (entries.some(([, child]) => child === undefined)) return undefined;
  return Object.fromEntries(entries);
}

/**
 * The application's functions as the core's engine holds them (`__script.describe`) and the
 * bundler's manifest declares them: where each runs, and what a call of one is routed to.
 */
export class Functions {
  private readonly described = new Map<string, Described>();

  constructor(
    described: readonly unknown[],
    readonly manifest?: RuntimeFunctionManifest,
  ) {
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

  /** What the bundler's manifest declares for a root function, when a manifest was given. */
  declared(fullName: string): RuntimeFunctionManifest[string][string] | undefined {
    const [file, name] = Functions.split(fullName);
    return this.manifest?.[file]?.[name];
  }

  /**
   * The arguments as a hosted call carries them: every local id swapped for its hosted id;
   * `pending` while a local-only id still has a write pending that may map it, and `unmapped`
   * once one has none, so it never will. Mappings only ever appear, so an id that mapped between
   * the reads is read again at once.
   */
  async hosted(
    store: StoreBinding,
    value: Record<string, unknown>,
  ): Promise<Record<string, unknown> | "pending" | "unmapped"> {
    while (true) {
      const blocked: Blocked[] = [];
      const args = record(await hostedValue(store, value, blocked));
      if (args !== undefined) return args;
      let mapped = false;
      for (const [table, id] of blocked) {
        if (await store.id.pending(table, id)) continue;
        if (hostedId(await store.id.read(table, id)) === undefined) return "unmapped";
        mapped = true;
      }
      if (!mapped) return "pending";
    }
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
