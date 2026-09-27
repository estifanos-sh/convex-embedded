import type { ValidatorJSON } from "convex/values";
import { record } from "../lib/record";
import { embeddedComponentModules } from "../component/local";
import { EmbeddedSchema } from "../schema/define";
import {
  EmbeddedDefinitionError,
  EmbeddedInvalidArgumentError,
  EmbeddedUnsupportedError,
} from "../lib/error";
import { Local, stampLocal } from "../local/internal";
import { validatorIdReferences, validatorIdValues } from "../schema/id";
import type { RuntimeStorageReader, StoreSchema } from "../storage/types";
import { Value } from "./value";
import { Ids, owner } from "./doc";
import { mapped, tables, type Schema } from "./database";
import type { FunctionPlacement, FunctionReference, RegisteredFunction } from "./functions";
import { functionName } from "./service";
import { Pointer } from "../lib/pointer";
import { fieldsJson, validatorJson } from "../schema/meta";
import { validateJson } from "./validate";

export type ModuleMap = Record<string, ModuleEntry>;
type ModuleExports = Record<string, unknown>;
type ModuleEntry = ModuleExports | (() => Promise<ModuleExports>);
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
    readonly manifest?: RuntimeFunctionManifest,
  ) {
    this.root = {
      instancePath: ROOT_INSTANCE,
      modules,
      schema: tables({
        ...storeSchema,
        tables: storeSchema.tables.filter((table) => !table.name.startsWith(EMBEDDED_TABLE_PREFIX)),
      }),
    };
    const ready = localModules ? this.ingest(localModules) : undefined;
    if (ready) void ready.catch(() => undefined);
    this.local = { configured: Object.keys(localModules ?? {}).length > 0, ready };
  }

  /** The scope at `path`: the root, or the embedded component's, built once. */
  scope(path: string): RuntimeScope {
    if (path === ROOT_INSTANCE) return this.root;
    if (path !== EMBEDDED_INSTANCE)
      throw new EmbeddedUnsupportedError(`Unsupported component instance: ${path}`);
    this.embedded ??= {
      instancePath: path,
      modules: embeddedComponentModules,
      schema: new Map(
        EmbeddedSchema.component.tables.map((table) => [
          table.name,
          { ...table, name: `${EMBEDDED_TABLE_PREFIX}${table.name}` },
        ]),
      ),
    };
    return this.embedded;
  }

  /** Where a reference executes: the current scope by name, or the child component it names. */
  address(ref: FunctionReference, current: RuntimeScope): { name: string; scope: RuntimeScope } {
    const referencePath = Registry.path(ref);
    if (!referencePath) return { name: functionName(ref), scope: current };
    const prefix = "_reference/childComponent/";
    if (!referencePath.startsWith(prefix)) {
      throw new EmbeddedUnsupportedError(
        `Unsupported component function reference: ${referencePath}`,
      );
    }
    if (current.instancePath !== ROOT_INSTANCE) {
      throw new EmbeddedUnsupportedError(
        "Nested component calls are not supported by the local runtime.",
      );
    }
    const [instance, ...modulePath] = referencePath.slice(prefix.length).split("/");
    const name = modulePath.pop();
    if (instance !== EMBEDDED_INSTANCE || name === undefined || modulePath.length === 0) {
      throw new EmbeddedUnsupportedError(
        `Unsupported component function reference: ${referencePath}`,
      );
    }
    return { name: `${modulePath.join("/")}:${name}`, scope: this.scope(instance) };
  }

  /** What the bundler's manifest declares for a root function, when a manifest was given. */
  declared(fullName: string): RuntimeFunctionManifest[string][string] | undefined {
    const [file, name] = split(fullName);
    return this.manifest?.[file]?.[name];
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
      throw new EmbeddedInvalidArgumentError(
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
    if (!entry) throw new EmbeddedInvalidArgumentError(`unknown module: ${file}`);
    const loading = typeof entry === "function" ? entry() : Promise.resolve(entry);
    const kept = loading.catch((error) => {
      this.modules.delete(key);
      throw error;
    });
    this.modules.set(key, kept);
    return kept;
  }

  /**
   * The arguments as a hosted call carries them: every local id swapped for its hosted id, or
   * `undefined` when one is still local-only and the call has to wait.
   */
  async hosted(
    store: RuntimeStorageReader,
    value: Record<string, unknown>,
  ): Promise<Record<string, unknown> | undefined> {
    return record(await hostedValue(store, value));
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
    const [file, name] = split(fullName);
    const module = await this.module(scope, file);
    const registered = Runnable.decode(
      module[name],
      scope.instancePath === EMBEDDED_INSTANCE ? "replicated" : undefined,
    );
    if (!registered)
      throw new EmbeddedInvalidArgumentError(`not a registered function: ${fullName}`);
    return registered;
  }

  private async ingest(localModules: LocalModuleMap): Promise<void> {
    await Promise.all(
      Object.entries(localModules).map(async ([moduleId, load]) => {
        const exports = record(await load()) ?? {};
        stampLocal(moduleId, exports);
        for (const [exportName, value] of Object.entries(exports)) {
          if (Local.decode(value) === undefined) continue;
          const registration = Runnable.decode(value);
          if (registration) this.device.set(`${moduleId}:${exportName}`, registration);
        }
      }),
    );
  }
}

/** A function's `file:export` name split; a bare file names its default export. */
function split(fullName: string): [file: string, name: string] {
  const sep = fullName.indexOf(":");
  return sep < 0 ? [fullName, "default"] : [fullName.slice(0, sep), fullName.slice(sep + 1)];
}

// A local-only id blocks the whole value; an absent field is dropped, which is what it means.
async function hostedValue(store: RuntimeStorageReader, value: unknown): Promise<unknown> {
  if (typeof value === "string") {
    const table = owner(value);
    const mapping = table === undefined ? undefined : await store.id.read(table, value);
    if (mapping === undefined) return value;
    return mapping.mapping === "local" ? undefined : mapping.convexId;
  }
  if (Array.isArray(value)) {
    const items = await Promise.all(value.map((item) => hostedValue(store, item)));
    return items.includes(undefined) ? undefined : items;
  }
  if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return value;
  const entries = await Promise.all(
    Object.entries(value)
      .filter(([, child]) => child !== undefined)
      .map(async ([key, child]) => [key, await hostedValue(store, child)] as const),
  );
  if (entries.some(([, child]) => child === undefined)) return undefined;
  return Object.fromEntries(entries);
}

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");

// A child-component reference is only its path under Convex's reference symbol, the shape
// Convex's own component proxy produces; the cast stands in for that proxy.
export function embeddedComponentReference(path: string): FunctionReference {
  const reference = { [TO_REFERENCE_PATH]: `_reference/childComponent/embedded/${path}` };
  return reference as unknown as FunctionReference;
}

/** One registered function as the runtime runs it: its metadata, and the checks on a call. */
export class Runnable {
  constructor(
    readonly kind: "query" | "mutation" | "action",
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
    const declared = field("__embeddedPlacement");
    const placement =
      declared === "replicated" || declared === "remote" || declared === "local"
        ? declared
        : builtInPlacement;
    if (placement === undefined) {
      throw new EmbeddedDefinitionError(
        "Embedded function registration is missing explicit placement metadata.",
      );
    }
    return new Runnable(
      kind,
      placement,
      field("isInternal") === true ? "internal" : "public",
      handler as Runnable["handler"],
      exported(field("exportArgs")) ?? undefined,
      exported(field("exportReturns")),
      disclosure(field("__embeddedMergeDisclosure")),
    );
  }

  /** Refuses a call of the wrong kind, of an internal function from outside, or across placements. */
  callable(
    ref: FunctionReference,
    kind: Runnable["kind"],
    options: { allowInternal?: boolean; callerPlacement?: FunctionPlacement },
  ): void {
    if (this.kind !== kind) {
      throw this.placement === "local"
        ? new EmbeddedInvalidArgumentError(
            `${functionName(ref)} is a local ${this.kind} and cannot be called as a ${kind}.`,
          )
        : new EmbeddedInvalidArgumentError(`${Registry.describe(ref)} is not a ${kind}`);
    }
    if (this.visibility === "internal" && !options.allowInternal) {
      throw this.placement === "local"
        ? new EmbeddedInvalidArgumentError(
            "Internal local functions are only callable from other local functions.",
          )
        : new EmbeddedInvalidArgumentError(
            `${Registry.describe(ref)} is internal and cannot be called from the public client.`,
          );
    }
    if (options.callerPlacement !== undefined && options.callerPlacement !== this.placement) {
      throw new EmbeddedInvalidArgumentError(
        `Embedded ${options.callerPlacement} functions cannot call ${this.placement} function ${Registry.describe(ref)}.`,
      );
    }
  }

  /** The JSON pointers at which the arguments carry ids, per the declared validator. */
  idPaths(args: Record<string, unknown>): string[] {
    const references = validatorIdReferences(this.argsJson, args);
    return [...new Set(references.map((reference) => reference.path))].sort();
  }

  /**
   * The arguments as the handler receives them: checked, settled unless `pending`, validated, and
   * with every hosted id the store maps swapped for its local id. A query admits an unmapped id
   * by validating a placeholder in its place and handing the handler the id as it came; a
   * mutation refuses it.
   */
  async resolve(
    store: RuntimeStorageReader,
    args: Record<string, unknown>,
    options: { checked?: boolean; pending?: boolean; query?: boolean } = {},
  ): Promise<Record<string, unknown>> {
    const hosted =
      store.remote === undefined
        ? []
        : validatorIdValues(this.argsJson, args).filter((ref) => owner(ref.id) === undefined);
    const resolved = hosted.length === 0 ? args : Value.clone(args);
    const validated = options.query && hosted.length ? Value.clone(args) : resolved;
    for (const ref of hosted) {
      const localId = await mapped(store, ref.table, ref.id);
      if (localId !== undefined) {
        Pointer.write(resolved, ref.path, localId);
        Pointer.write(validated, ref.path, localId);
      } else if (options.query) {
        Pointer.write(validated, ref.path, `${ref.table}|${"0".repeat(32)}`);
      } else {
        throw new EmbeddedUnsupportedError(
          `mutation argument at ${ref.path} references a hosted ${ref.table} id that is not disclosed locally`,
        );
      }
    }
    const checked = options.checked && hosted.length === 0 ? validated : Value.object(validated);
    if (!options.pending) Value.settled(checked, "function arguments");
    if (this.argsJson) validateJson(checked, this.argsJson, "args");
    else Value.verify(checked, "args");
    return options.query && hosted.length ? resolved : checked;
  }

  result(value: unknown, allowPending = false): unknown {
    const checked = Value.check(value, allowPending ? undefined : "function return value");
    if (this.returnsJson) validateJson(checked, this.returnsJson, "return value");
    return checked;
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

// Convex's registered functions carry their validators as `exportArgs()`/`exportReturns()`
// JSON text (`null` for an undeclared return); the parse is the one place that text becomes the
// declared shape.
function exported(value: unknown): ValidatorJSON | null | undefined {
  if (typeof value !== "function") return undefined;
  const text: unknown = value();
  return typeof text === "string" ? (Value.parse(text) as ValidatorJSON | null) : undefined;
}
