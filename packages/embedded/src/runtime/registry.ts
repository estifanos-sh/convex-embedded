import type { ValidatorJSON } from "convex/values";
import { record } from "../lib/record";
import { embeddedComponentModules } from "../component/local";
import { EmbeddedSchema } from "../schema/define";
import { EmbeddedUnsupportedError } from "../lib/error";
import { Local, stampLocal } from "../local/internal";
import { validatorIdReferences, validatorIdValues, type ValidatorIdValue } from "../schema/id";
import type { RuntimeStorageReader, StoreSchema } from "../storage/types";
import { Value } from "./value";
import { Ids, owner } from "./doc";
import { mapped, tables, type Schema } from "./database";
import type { FunctionPlacement, FunctionReference, RegisteredFunction } from "./functions";
import { functionName } from "./service";
import { jsonPointerSlot } from "./subscription";
import { fieldsJson, validatorJson } from "../schema/meta";
import { validateJson } from "./validate";

export type ModuleMap = Record<string, ModuleEntry>;
export type ModuleExports = Record<string, unknown>;
export type ModuleEntry = ModuleExports | (() => Promise<ModuleExports>);
export type LocalModuleMap = Record<string, () => Promise<unknown>>;

export const LOCAL_FUNCTION_PREFIX = "local/";
export const LOCAL_UNCONFIGURED_ERROR =
  "No local directory is configured; pass the local option to the bundler adapter.";

export const ROOT_INSTANCE = "";
const EMBEDDED_INSTANCE = "embedded";
// The store prefixes the embedded component's tables so they share the application's layout.
const EMBEDDED_TABLE_PREFIX = "__e_";

export type RuntimeFunctionManifest = Record<
  string,
  Record<
    string,
    {
      kind: "query" | "mutation" | "action";
      placement: "replicated" | "remote";
      visibility: "public" | "internal";
      merge?: Readonly<Record<string, readonly string[]>>;
    }
  >
>;

/** Where a function executes: its module map and the store tables it reads, by their own names. */
export interface RuntimeScope {
  instancePath: string;
  modules: ModuleMap;
  schema: Schema;
}

export type FunctionKind = "query" | "mutation" | "action";

/**
 * Owns the scopes a runtime can execute in — the application's root and the embedded component's —
 * and loads and caches the functions each scope's modules register; device-only modules load once.
 */
export class Registry {
  readonly root: RuntimeScope;
  readonly local: { readonly configured: boolean; readonly ready?: Promise<void> };
  readonly ids = new Ids();
  private embedded: RuntimeScope | undefined;
  private readonly modules = new Map<string, Promise<ModuleExports>>();
  private readonly functions = new Map<string, Promise<Runnable>>();
  private readonly device = new Map<string, Runnable>();

  constructor(
    modules: ModuleMap,
    storeSchema: StoreSchema,
    localModules: LocalModuleMap | undefined,
  ) {
    this.root = {
      instancePath: ROOT_INSTANCE,
      modules,
      schema: tables({
        ...storeSchema,
        tables: storeSchema.tables.filter((table) => !table.name.startsWith(EMBEDDED_TABLE_PREFIX)),
      }),
    };
    const ready = localModules ? ingestLocalModules(localModules, this.device) : undefined;
    if (ready) void ready.catch(() => undefined);
    this.local = { configured: Object.keys(localModules ?? {}).length > 0, ready };
  }

  /** The scope at `path`: the root, or the embedded component's, built once. */
  scope(path: string): RuntimeScope {
    if (path === ROOT_INSTANCE) return this.root;
    if (path !== EMBEDDED_INSTANCE) throw new Error(`Unsupported component instance: ${path}`);
    this.embedded ??= {
      instancePath: path,
      modules: embeddedComponentModules,
      schema: tables(EmbeddedSchema.component),
    };
    return this.embedded;
  }

  /** Where a reference executes: the current scope by name, or the child component it names. */
  address(ref: FunctionReference, current: RuntimeScope): { name: string; scope: RuntimeScope } {
    const referencePath = Registry.path(ref);
    if (!referencePath) return { name: functionName(ref), scope: current };
    const prefix = "_reference/childComponent/";
    if (!referencePath.startsWith(prefix)) {
      throw new Error(`Unsupported component function reference: ${referencePath}`);
    }
    if (current.instancePath !== ROOT_INSTANCE) {
      throw new Error("Nested component calls are not supported by the local runtime.");
    }
    const [instance, ...modulePath] = referencePath.slice(prefix.length).split("/");
    const name = modulePath.pop();
    if (instance !== EMBEDDED_INSTANCE || name === undefined || modulePath.length === 0) {
      throw new Error(`Unsupported component function reference: ${referencePath}`);
    }
    return { name: `${modulePath.join("/")}:${name}`, scope: this.scope(instance) };
  }

  async resolve(scope: RuntimeScope, name: string): Promise<Runnable> {
    if (!name.startsWith(LOCAL_FUNCTION_PREFIX) || scope.instancePath !== ROOT_INSTANCE) {
      const key = `${scope.instancePath}\0${name}`;
      const cached = this.functions.get(key);
      if (cached) return cached;
      const loading = this.load(scope, name).catch((error) => {
        this.functions.delete(key);
        throw error;
      });
      this.functions.set(key, loading);
      return loading;
    }
    if (this.local.ready) await this.local.ready;
    const local = this.device.get(name);
    if (!local) {
      throw new Error(
        this.local.configured
          ? `${name} is not registered under the configured local directories.`
          : LOCAL_UNCONFIGURED_ERROR,
      );
    }
    return local;
  }

  module(scope: RuntimeScope, file: string): Promise<ModuleExports> {
    const key = `${scope.instancePath}\0${file}`;
    const cached = this.modules.get(key);
    if (cached) return cached;
    const entry = scope.modules[file];
    if (!entry) throw new Error(`unknown module: ${file}`);
    const loading = typeof entry === "function" ? entry() : Promise.resolve(entry);
    const kept = loading.catch((error) => {
      this.modules.delete(key);
      throw error;
    });
    this.modules.set(key, kept);
    return kept;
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

  private async load(scope: RuntimeScope, fullName: string): Promise<Runnable> {
    const sep = fullName.indexOf(":");
    const file = sep < 0 ? fullName : fullName.slice(0, sep);
    const name = sep < 0 ? "default" : fullName.slice(sep + 1);
    const module = await this.module(scope, file);
    const registered = Runnable.decode(
      module[name],
      scope.instancePath === EMBEDDED_INSTANCE ? "replicated" : undefined,
    );
    if (!registered) throw new Error(`not a registered function: ${fullName}`);
    return registered;
  }
}

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");

// A child-component reference is only its path under Convex's reference symbol, the shape
// Convex's own component proxy produces; the cast stands in for that proxy.
export function embeddedComponentReference(path: string): FunctionReference {
  const reference = { [TO_REFERENCE_PATH]: `_reference/childComponent/embedded/${path}` };
  return reference as unknown as FunctionReference;
}

export const SYSTEM_MODULES: ReadonlySet<string> = new Set([
  "convex.config",
  "auth.config",
  "crons",
  "http",
]);

export interface CallOptions {
  allowInternal?: boolean;
  callerPlacement?: FunctionPlacement;
}

/** One registered function as the runtime runs it: its metadata, and the checks on a call. */
export class Runnable {
  constructor(
    readonly kind: FunctionKind,
    readonly placement: FunctionPlacement,
    readonly visibility: "public" | "internal",
    readonly handler: (ctx: unknown, args: Record<string, unknown>) => unknown,
    readonly argsJson?: ValidatorJSON,
    readonly returnsJson?: ValidatorJSON | null,
    readonly mergeDisclosure?: Readonly<Record<string, readonly string[]>>,
  ) {}

  static decode(value: unknown, builtInPlacement?: FunctionPlacement): Runnable | undefined {
    if (typeof value === "object" && value !== null && "kind" in value) {
      const candidate = value as RegisteredFunction;
      if (
        candidate.kind === "query" ||
        candidate.kind === "mutation" ||
        candidate.kind === "action"
      ) {
        return new Runnable(
          candidate.kind,
          candidate.placement,
          candidate.visibility ?? "public",
          candidate.handler as Runnable["handler"],
          candidate.args && { type: "object", value: fieldsJson(candidate.args) },
          candidate.returns && validatorJson(candidate.returns),
          candidate.merge,
        );
      }
    }
    if (typeof value !== "function") return undefined;
    // A Convex registration is the handler function carrying its metadata as own properties.
    const field = (key: string): unknown => Reflect.get(value, key);
    const handler = field("__embeddedHandler") ?? field("_handler");
    if (typeof handler !== "function") return undefined;
    const kind =
      field("isQuery") === true
        ? "query"
        : field("isMutation") === true
          ? "mutation"
          : field("isAction") === true
            ? "action"
            : undefined;
    if (!kind) return undefined;
    return new Runnable(
      kind,
      embeddedPlacement(field("__embeddedPlacement"), builtInPlacement),
      field("isInternal") === true ? "internal" : "public",
      handler as Runnable["handler"],
      exported(field("exportArgs")) ?? undefined,
      exported(field("exportReturns")),
      disclosure(field("__embeddedMergeDisclosure")),
    );
  }

  /** Refuses a call of the wrong kind, of an internal function from outside, or across placements. */
  callable(ref: FunctionReference, kind: FunctionKind, options: CallOptions): void {
    if (this.kind !== kind) {
      throw this.placement === "local"
        ? new Error(
            `${functionName(ref)} is a local ${this.kind} and cannot be called as a ${kind}.`,
          )
        : new Error(`${Registry.describe(ref)} is not a ${kind}`);
    }
    if (this.visibility === "internal" && !options.allowInternal) {
      throw this.placement === "local"
        ? new Error("Internal local functions are only callable from other local functions.")
        : new Error(
            `${Registry.describe(ref)} is internal and cannot be called from the public client.`,
          );
    }
    if (options.callerPlacement !== undefined && options.callerPlacement !== this.placement) {
      throw new Error(
        `Embedded ${options.callerPlacement} functions cannot call ${this.placement} function ${Registry.describe(ref)}.`,
      );
    }
  }

  /** The JSON pointers at which the arguments carry ids, per the declared validator. */
  idPaths(args: Record<string, unknown>): string[] {
    const references = validatorIdReferences(this.argsJson, args);
    return [...new Set(references.map((reference) => reference.path))].sort();
  }

  /** The arguments as the handler receives them: checked, settled, and validated. */
  args(
    args: Record<string, unknown>,
    argsChecked = false,
    allowPending = false,
  ): Record<string, unknown> {
    const checked = argsChecked ? args : Value.object(args);
    if (!allowPending) Value.settled(checked, "function arguments");
    if (this.argsJson) validateJson(checked, this.argsJson, "args");
    else Value.verify(checked, "args");
    return checked;
  }

  /**
   * A query's arguments with every hosted id the store maps swapped for its local id; an unmapped
   * one validates as a placeholder and reaches the handler as it came.
   */
  async admit(
    store: RuntimeStorageReader,
    args: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    const hosted = store.remote === undefined ? [] : this.hostedIds(args);
    if (hosted.length === 0) return this.args(args);
    const handlerArgs = Value.clone(args);
    const validationArgs = Value.clone(args);
    for (const ref of hosted) {
      const localId = await mapped(store, ref.table, ref.id);
      if (localId !== undefined) {
        jsonPointerSlot(handlerArgs, ref.path)?.write(localId);
        jsonPointerSlot(validationArgs, ref.path)?.write(localId);
      } else {
        jsonPointerSlot(validationArgs, ref.path)?.write(`${ref.table}|${"0".repeat(32)}`);
      }
    }
    this.args(validationArgs);
    return handlerArgs;
  }

  /** A mutation's arguments with every hosted id swapped for its local id; an unmapped one refuses. */
  async resolve(
    store: RuntimeStorageReader,
    args: Record<string, unknown>,
    argsChecked: boolean,
    allowPending = false,
  ): Promise<Record<string, unknown>> {
    const hosted = store.remote === undefined ? [] : this.hostedIds(args);
    if (hosted.length === 0) return this.args(args, argsChecked, allowPending);
    const resolved = Value.clone(args);
    for (const ref of hosted) {
      const localId = await mapped(store, ref.table, ref.id);
      if (localId === undefined) {
        throw new EmbeddedUnsupportedError(
          `mutation argument at ${ref.path} references a hosted ${ref.table} id that is not disclosed locally`,
        );
      }
      jsonPointerSlot(resolved, ref.path)?.write(localId);
    }
    return this.args(resolved, false, allowPending);
  }

  result(value: unknown, allowPending = false): unknown {
    const checked = Value.check(value);
    if (!allowPending) Value.settled(checked, "function return value");
    if (this.returnsJson) validateJson(checked, this.returnsJson, "return value");
    return checked;
  }

  private hostedIds(args: Record<string, unknown>): ValidatorIdValue[] {
    return validatorIdValues(this.argsJson, args).filter((ref) => owner(ref.id) === undefined);
  }
}

function disclosure(value: unknown): Readonly<Record<string, readonly string[]>> | undefined {
  const fields = record(value);
  if (fields === undefined) return undefined;
  const out: Record<string, readonly string[]> = {};
  for (const [table, names] of Object.entries(fields)) {
    if (!Array.isArray(names)) return undefined;
    const declared: string[] = [];
    for (const name of names) {
      if (typeof name !== "string") return undefined;
      declared.push(name);
    }
    out[table] = declared;
  }
  return out;
}

export function manifestFunction(
  manifest: RuntimeFunctionManifest | undefined,
  fullName: string,
): RuntimeFunctionManifest[string][string] | undefined {
  if (!manifest) return undefined;
  const separator = fullName.indexOf(":");
  const moduleId = separator < 0 ? fullName : fullName.slice(0, separator);
  const exportName = separator < 0 ? "default" : fullName.slice(separator + 1);
  return manifest[moduleId]?.[exportName];
}

export async function mapHostedArguments(
  store: RuntimeStorageReader,
  value: Record<string, unknown>,
): Promise<Record<string, unknown> | undefined> {
  const hosted = await mapHostedValue(store, value);
  return hosted === blockedHostedValue ? undefined : record(hosted);
}

const blockedHostedValue = Symbol("blockedHostedValue");

async function mapHostedValue(store: RuntimeStorageReader, value: unknown): Promise<unknown> {
  if (typeof value === "string") {
    const table = owner(value);
    if (!table) return value;
    const mapping = await store.id.read(table, value);
    if (!mapping) return value;
    if (mapping.mapping === "mapped") return mapping.convexId;
    if (mapping.mapping === "deleted" && mapping.convexId !== undefined) return mapping.convexId;
    return blockedHostedValue;
  }
  if (Array.isArray(value)) {
    const items = await Promise.all(value.map((item) => mapHostedValue(store, item)));
    return items.includes(blockedHostedValue) ? blockedHostedValue : items;
  }
  if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return value;
  const entries = await Promise.all(
    Object.entries(value).map(
      async ([key, child]) => [key, await mapHostedValue(store, child)] as const,
    ),
  );
  if (entries.some(([, child]) => child === blockedHostedValue)) return blockedHostedValue;
  return Object.fromEntries(entries);
}

async function ingestLocalModules(
  localModules: LocalModuleMap,
  table: Map<string, Runnable>,
): Promise<void> {
  await Promise.all(
    Object.entries(localModules).map(async ([moduleId, load]) => {
      const exports = record(await load()) ?? {};
      stampLocal(moduleId, exports);
      for (const [exportName, value] of Object.entries(exports)) {
        if (Local.decode(value) === undefined) continue;
        const registration = Runnable.decode(value);
        if (registration) table.set(`${moduleId}:${exportName}`, registration);
      }
    }),
  );
}

function embeddedPlacement(
  placement: unknown,
  builtInPlacement?: FunctionPlacement,
): FunctionPlacement {
  if (placement === "replicated" || placement === "remote" || placement === "local") {
    return placement;
  }
  if (builtInPlacement !== undefined) return builtInPlacement;
  throw new Error("Embedded function registration is missing explicit placement metadata.");
}

// Convex's registered functions carry their validators as `exportArgs()`/`exportReturns()`
// JSON text (`null` for an undeclared return); the parse is the one place that text becomes the
// declared shape.
function exported(value: unknown): ValidatorJSON | null | undefined {
  if (typeof value !== "function") return undefined;
  const text: unknown = value();
  return typeof text === "string" ? (Value.parse(text) as ValidatorJSON | null) : undefined;
}
