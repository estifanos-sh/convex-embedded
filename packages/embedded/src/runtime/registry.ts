import type { GenericValidator, PropertyValidators, ValidatorJSON } from "convex/values";
import { record } from "../lib/record";
import { embeddedComponentModules } from "../component/local";
import { embeddedComponentStoreSchema } from "../schema/define";
import { EmbeddedUnsupportedError } from "../lib/error";
import { localFunction, stampLocal } from "../local/internal";
import { validatorIdReferences, validatorIdValues, type ValidatorIdValue } from "../schema/id";
import type { RuntimeStorageWriter, StoreSchema, WriteBatch } from "../storage/types";
import { assertNoPendingCommitTs, pendingCommitTsRead } from "./pending";
import { assertValueWalk, cloneTree, check, checkObject } from "./codec";
import { mapped, tables, type Schema } from "./database";
import { ROOT_INSTANCE, type ComponentInstancePath } from "./components";
import type { FunctionPlacement, FunctionReference, RegisteredFunction } from "./functions";
import { functionName } from "./service";
import { jsonPointerSlot } from "./subscription";
import { validateFields, validateJson, validateValue } from "./validate";

export type ModuleMap = Record<string, ModuleEntry>;
export type ModuleExports = Record<string, unknown>;
export type ModuleEntry = ModuleExports | (() => Promise<ModuleExports>);
export type LocalModuleMap = Record<string, () => Promise<unknown>>;

export const LOCAL_FUNCTION_PREFIX = "local/";
export const LOCAL_UNCONFIGURED_ERROR =
  "No local directory is configured; pass the local option to the bundler adapter.";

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

export interface RuntimeScope {
  instancePath: ComponentInstancePath;
  modules: ModuleMap;
  schema: Schema;
}

export interface RunnableFunction {
  kind: "query" | "mutation" | "action";
  placement: FunctionPlacement;
  args?: PropertyValidators;
  returns?: GenericValidator;
  argsJson?: ValidatorJSON;
  returnsJson?: ValidatorJSON | null;
  visibility: "public" | "internal";
  handler: (ctx: unknown, args: Record<string, unknown>) => unknown;
  mergeDisclosure?: Readonly<Record<string, readonly string[]>>;
}

export interface FunctionRegistry {
  readonly local: { readonly configured: boolean; readonly ready?: Promise<void> };
  resolve(scope: RuntimeScope, name: string): Promise<RunnableFunction>;
  loadModule(scope: RuntimeScope, file: string): Promise<ModuleExports>;
}

export function createFunctionRegistry(options: {
  localModules?: LocalModuleMap;
}): FunctionRegistry {
  const moduleCache = new Map<string, Promise<ModuleExports>>();
  const functionCache = new Map<string, Promise<RunnableFunction>>();
  const localFunctions = new Map<string, RunnableFunction>();
  const localConfigured = Object.keys(options.localModules ?? {}).length > 0;
  const localReady = options.localModules
    ? ingestLocalModules(options.localModules, localFunctions)
    : undefined;
  if (localReady) void localReady.catch(() => undefined);
  return {
    local: { configured: localConfigured, ready: localReady },
    async resolve(scope, name) {
      if (!name.startsWith(LOCAL_FUNCTION_PREFIX) || scope.instancePath !== ROOT_INSTANCE) {
        return await loadFunction(
          scope.modules,
          moduleCache,
          functionCache,
          scope.instancePath,
          name,
        );
      }
      if (localReady) await localReady;
      const local = localFunctions.get(name);
      if (!local) {
        throw new Error(
          localConfigured
            ? `${name} is not registered under the configured local directories.`
            : LOCAL_UNCONFIGURED_ERROR,
        );
      }
      return local;
    },
    loadModule(scope, file) {
      return loadModule(scope.modules, moduleCache, scope.instancePath, file);
    },
  };
}

export function createRootScope(modules: ModuleMap, storeSchema: StoreSchema): RuntimeScope {
  return {
    instancePath: ROOT_INSTANCE,
    modules,
    schema: tables({
      ...storeSchema,
      tables: storeSchema.tables.filter((table) => !table.name.startsWith("__e_")),
    }),
  };
}

export function resolveFunctionAddress(
  ref: FunctionReference,
  currentScope: RuntimeScope,
): { name: string; scope: RuntimeScope } {
  const referencePath = extractReferencePath(ref);
  if (!referencePath) return { name: functionName(ref), scope: currentScope };
  const prefix = "_reference/childComponent/";
  if (!referencePath.startsWith(prefix)) {
    throw new Error(`Unsupported component function reference: ${referencePath}`);
  }
  if (currentScope.instancePath !== ROOT_INSTANCE) {
    throw new Error("Nested component calls are not supported by the local runtime.");
  }
  const [instance, ...modulePath] = referencePath.slice(prefix.length).split("/");
  const name = modulePath.pop();
  if (instance !== "embedded" || name === undefined || modulePath.length === 0) {
    throw new Error(`Unsupported component function reference: ${referencePath}`);
  }
  return {
    name: `${modulePath.join("/")}:${name}`,
    scope: {
      instancePath: instance,
      modules: embeddedComponentModules,
      schema: tables(embeddedComponentStoreSchema()),
    },
  };
}

export function describeRef(ref: FunctionReference): string {
  try {
    return functionName(ref);
  } catch {
    return JSON.stringify(ref);
  }
}

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");

// A child-component reference is only its path under Convex's reference symbol, the shape
// Convex's own component proxy produces; the cast stands in for that proxy.
export function embeddedComponentReference(path: string): FunctionReference {
  const reference = { [TO_REFERENCE_PATH]: `_reference/childComponent/embedded/${path}` };
  return reference as unknown as FunctionReference;
}

// Convex's component references are proxies that answer the symbol on read, not on `in`.
export function extractReferencePath(ref: FunctionReference): string | null {
  if (typeof ref !== "object") return null;
  const value: unknown = Reflect.get(ref, TO_REFERENCE_PATH);
  return typeof value === "string" ? value : null;
}

export const SYSTEM_MODULES: ReadonlySet<string> = new Set([
  "convex.config",
  "auth.config",
  "crons",
  "http",
]);

export function runnable(
  value: unknown,
  builtInPlacement?: FunctionPlacement,
): RunnableFunction | undefined {
  if (typeof value === "object" && value !== null && "kind" in value) {
    const candidate = value as RegisteredFunction;
    if (
      candidate.kind === "query" ||
      candidate.kind === "mutation" ||
      candidate.kind === "action"
    ) {
      return {
        kind: candidate.kind,
        placement: candidate.placement,
        args: candidate.args,
        returns: candidate.returns,
        visibility: candidate.visibility ?? "public",
        handler: candidate.handler as RunnableFunction["handler"],
        ...(candidate.merge === undefined ? {} : { mergeDisclosure: candidate.merge }),
      };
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
  return {
    kind,
    placement: embeddedPlacement(field("__embeddedPlacement"), builtInPlacement),
    handler: handler as RunnableFunction["handler"],
    mergeDisclosure: disclosure(field("__embeddedMergeDisclosure")),
    visibility: field("isInternal") === true ? "internal" : "public",
    argsJson: exportedValidator(field("exportArgs")),
    returnsJson: exportedReturns(field("exportReturns")),
  };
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

export function ensureSamePlacement(
  fn: RunnableFunction,
  ref: FunctionReference,
  callerPlacement: FunctionPlacement | undefined,
): void {
  if (callerPlacement === undefined || callerPlacement === fn.placement) return;
  throw new Error(
    `Embedded ${callerPlacement} functions cannot call ${fn.placement} function ${describeRef(ref)}.`,
  );
}

export function ensureVisible(
  fn: RunnableFunction,
  ref: FunctionReference,
  options: { allowInternal?: boolean },
): void {
  if (fn.visibility !== "internal" || options.allowInternal) return;
  if (fn.placement === "local") {
    throw new Error("Internal local functions are only callable from other local functions.");
  }
  throw new Error(`${describeRef(ref)} is internal and cannot be called from the public client.`);
}

export function kindMismatch(
  fn: RunnableFunction,
  ref: FunctionReference,
  kind: "query" | "mutation",
): Error {
  return fn.placement === "local"
    ? new Error(`${functionName(ref)} is a local ${fn.kind} and cannot be called as a ${kind}.`)
    : new Error(`${describeRef(ref)} is not a ${kind}`);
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

export function idPathsForArgs(fn: RunnableFunction, args: Record<string, unknown>): string[] {
  const references = validatorIdReferences(fn.args ?? fn.argsJson, args);
  return [...new Set(references.map((reference) => reference.path))].sort();
}

export async function mapHostedArguments(
  store: RuntimeStorageWriter,
  value: Record<string, unknown>,
): Promise<Record<string, unknown> | undefined> {
  const hosted = await mapHostedValue(store, value);
  return hosted === blockedHostedValue ? undefined : record(hosted);
}

const blockedHostedValue = Symbol("blockedHostedValue");

async function mapHostedValue(store: RuntimeStorageWriter, value: unknown): Promise<unknown> {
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

import { owner } from "./doc";

export function validateArgs(
  fn: RunnableFunction,
  args: Record<string, unknown>,
  argsChecked = false,
  allowPending = false,
): Record<string, unknown> {
  const checked = argsChecked ? args : checkObject(args);
  if (!allowPending) assertNoPendingCommitTs(checked, "function arguments");
  if (fn.args) validateFields(checked, fn.args, "args");
  else if (fn.argsJson) validateJson(checked, fn.argsJson, "args");
  else assertValueWalk(checked, "args");
  return checked;
}

function hostedIdArgs(fn: RunnableFunction, args: Record<string, unknown>): ValidatorIdValue[] {
  return validatorIdValues(fn.args ?? fn.argsJson, args).filter(
    (ref) => owner(ref.id) === undefined,
  );
}

function placeholderLocalId(table: string): string {
  return `${table}|${"0".repeat(32)}`;
}

export async function admitArgs(
  store: RuntimeStorageWriter,
  fn: RunnableFunction,
  args: Record<string, unknown>,
): Promise<Record<string, unknown>> {
  if (store.remote === undefined) return validateArgs(fn, args);
  const hosted = hostedIdArgs(fn, args);
  if (hosted.length === 0) return validateArgs(fn, args);
  const handlerArgs = cloneTree(args);
  const validationArgs = cloneTree(args);
  for (const ref of hosted) {
    const localId = await mapped(store, ref.table, ref.id);
    if (localId !== undefined) {
      jsonPointerSlot(handlerArgs, ref.path)?.write(localId);
      jsonPointerSlot(validationArgs, ref.path)?.write(localId);
    } else {
      jsonPointerSlot(validationArgs, ref.path)?.write(placeholderLocalId(ref.table));
    }
  }
  validateArgs(fn, validationArgs);
  return handlerArgs;
}

export async function resolveMutationArgs(
  store: RuntimeStorageWriter,
  fn: RunnableFunction,
  args: Record<string, unknown>,
  argsChecked: boolean,
  allowPending = false,
): Promise<Record<string, unknown>> {
  if (store.remote === undefined) return validateArgs(fn, args, argsChecked, allowPending);
  const hosted = hostedIdArgs(fn, args);
  if (hosted.length === 0) return validateArgs(fn, args, argsChecked, allowPending);
  const resolved = cloneTree(args);
  for (const ref of hosted) {
    const localId = await mapped(store, ref.table, ref.id);
    if (localId === undefined) {
      throw new EmbeddedUnsupportedError(
        `mutation argument at ${ref.path} references a hosted ${ref.table} id that is not disclosed locally`,
      );
    }
    jsonPointerSlot(resolved, ref.path)?.write(localId);
  }
  return validateArgs(fn, resolved, false, allowPending);
}

export function validateReturn(
  fn: RunnableFunction,
  value: unknown,
  allowPending = false,
): unknown {
  const checked = check(value);
  if (!allowPending) assertNoPendingCommitTs(checked, "function return value");
  if (fn.returns) validateValue(checked, fn.returns, "return value");
  else if (fn.returnsJson) validateJson(checked, fn.returnsJson, "return value");
  return checked;
}

export function resolveBatchCommitTs(batch: WriteBatch, timestamp: bigint): void {
  for (const write of batch.docWrites) write.data = pendingCommitTsRead(write.data, timestamp);
  for (const write of batch.localFieldWrites ?? []) {
    write.value = pendingCommitTsRead(write.value, timestamp);
  }
}

async function ingestLocalModules(
  localModules: LocalModuleMap,
  table: Map<string, RunnableFunction>,
): Promise<void> {
  await Promise.all(
    Object.entries(localModules).map(async ([moduleId, load]) => {
      const exports = record(await load()) ?? {};
      stampLocal(moduleId, exports);
      for (const [exportName, value] of Object.entries(exports)) {
        if (!localFunction(value)) continue;
        const registration = runnable(value);
        if (registration) table.set(`${moduleId}:${exportName}`, registration);
      }
    }),
  );
}

async function loadFunction(
  modules: ModuleMap,
  moduleCache: Map<string, Promise<ModuleExports>>,
  functionCache: Map<string, Promise<RunnableFunction>>,
  instancePath: ComponentInstancePath,
  fullName: string,
): Promise<RunnableFunction> {
  const functionCacheKey = `${instancePath}\0${fullName}`;
  const cached = functionCache.get(functionCacheKey);
  if (cached) return cached;
  const loading = loadFunctionUncached(modules, moduleCache, instancePath, fullName).catch(
    (error) => {
      functionCache.delete(functionCacheKey);
      throw error;
    },
  );
  functionCache.set(functionCacheKey, loading);
  return loading;
}

async function loadFunctionUncached(
  modules: ModuleMap,
  moduleCache: Map<string, Promise<ModuleExports>>,
  instancePath: ComponentInstancePath,
  fullName: string,
): Promise<RunnableFunction> {
  const sep = fullName.indexOf(":");
  const file = sep < 0 ? fullName : fullName.slice(0, sep);
  const name = sep < 0 ? "default" : fullName.slice(sep + 1);
  const module = await loadModule(modules, moduleCache, instancePath, file);
  const registered = runnable(module[name], instancePath === "embedded" ? "replicated" : undefined);
  if (!registered) throw new Error(`not a registered function: ${fullName}`);
  return registered;
}

function loadModule(
  modules: ModuleMap,
  moduleCache: Map<string, Promise<ModuleExports>>,
  instancePath: ComponentInstancePath,
  file: string,
): Promise<ModuleExports> {
  const cacheKey = `${instancePath}\0${file}`;
  const cached = moduleCache.get(cacheKey);
  if (cached) return cached;
  const entry = modules[file];
  if (!entry) throw new Error(`unknown module: ${file}`);
  const loading = typeof entry === "function" ? entry() : Promise.resolve(entry);
  const cachedLoading = loading.catch((error) => {
    moduleCache.delete(cacheKey);
    throw error;
  });
  moduleCache.set(cacheKey, cachedLoading);
  return cachedLoading;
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
// JSON text; the parse is the one place that text becomes the declared shape.
function exportedValidator(value: unknown): ValidatorJSON | undefined {
  if (typeof value !== "function") return undefined;
  const text: unknown = value();
  return typeof text === "string" ? (JSON.parse(text) as ValidatorJSON) : undefined;
}

function exportedReturns(value: unknown): ValidatorJSON | null | undefined {
  if (typeof value !== "function") return undefined;
  const text: unknown = value();
  return typeof text === "string" ? (JSON.parse(text) as ValidatorJSON | null) : undefined;
}
