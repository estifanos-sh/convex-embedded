/**
 * Utilities for discovering Convex files for embedded bundler adapters.
 *
 * @remarks
 * Framework adapters use this entrypoint to build the virtual module consumed
 * by the browser runtime. Application code usually uses
 * `@estifanos-sh/convex-embedded/vite` or `@estifanos-sh/convex-embedded/unplugin` instead.
 *
 * @packageDocumentation
 */
import type { Dirent } from "node:fs";
import { createHash } from "node:crypto";
import { mkdir, readFile, readdir, rename, stat, writeFile } from "node:fs/promises";
import path from "node:path";

import { CURRENT_MOBILE_BRIDGE_CONTRACT_ID } from "../expo/contract";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";
import type { EmbeddedSchemaAnalysis } from "../schema/define";
import {
  hasUseNodeDirective,
  IDENTIFIER,
  indexOfTopLevel,
  LOCAL_EXPORT_ALIAS,
  LOCAL_VARIABLE_EXPORT,
  maskAmbientDeclarations,
  maskCommentsAndStrings,
  readLocalExportNames,
  splitTopLevel,
  stripJsonComments,
} from "./lexical";
import {
  generatedSchema,
  renderEmbeddedGenerated as renderGenerated,
  type EmbeddedGeneratedIdentity,
  type EmbeddedGeneratedSchema,
} from "./generated";
import { record } from "../lib/record";
import {
  evaluate,
  projectImport,
  sourcePath,
  type ProjectResolver,
  type EvaluatedModule,
  type Registration,
} from "./evaluate";
import { inside } from "./path";

export {
  renderEmbeddedGenerated,
  type EmbeddedGeneratedIdentity,
  type EmbeddedGeneratedSchema,
} from "./generated";

/**
 * Input for building the embedded Convex virtual module.
 *
 * @example
 * ```ts
 * const bundle = await createEmbeddedBundle({
 *   analysis: analyzeEmbeddedSchema(schema),
 *   root: process.cwd(),
 *   convexDir: "convex",
 * });
 * ```
 *
 * @public
 */
export interface EmbeddedBundleInput {
  /** Placement analysis of the live Convex schema the build is compiled against. */
  analysis: EmbeddedSchemaAnalysis;

  /**
   * Project root used to resolve `convexDir`.
   *
   * @defaultValue `process.cwd()`
   */
  root?: string;

  /**
   * Convex source directory, relative to `root` unless absolute.
   *
   * @defaultValue `"convex"`
   */
  convexDir?: string;

  /**
   * Schema file path, relative to `convexDir` unless absolute.
   *
   * @defaultValue `"schema.ts"`
   */
  schemaPath?: string;

  /**
   * Device-only function directories, relative to `root` unless absolute.
   *
   * Modules under these roots never reach the deployment: the device runtime
   * imports them through the virtual registry, and application graphs import
   * the same sources directly.
   */
  local?: string | string[];

  /**
   * Checked-in generated Embedded contract, relative to `convexDir`.
   *
   * This lives beside the application entrypoint, outside Convex's reserved
   * `_generated` directory. Convex owns and rewrites that directory whenever
   * its own code generator runs.
   *
   * @defaultValue `"embedded.generated.ts"`
   */
  generatedPath?: string;
}

/** Generated embedded contract source and the bundle used to produce it. */
export interface GenerateEmbeddedResult {
  bundle: EmbeddedBundleResult;
  path: string;
  source: string;
}

/**
 * A Convex module the scan could name but found no embedded registration in.
 *
 * @public
 */
export interface EmbeddedModuleDiagnostic {
  code: "no-registrations";

  /** The module's own exported names, sorted. */
  exports: string[];

  /** Absolute path to the module source. */
  file: string;

  moduleId: string;
}

/**
 * Rendered embedded bundle consumed by bundler adapters.
 *
 * @remarks
 * `modules` excludes the schema file and generated Convex files.
 *
 * @public
 */
export interface EmbeddedBundleResult {
  /**
   * Absolute path to the Convex schema file.
   */
  schemaPath: string;

  /** Checked-in generated Embedded contract path. */
  generatedPath: string;

  /**
   * Convex module IDs mapped to absolute source file paths.
   */
  modules: Record<string, string>;

  /**
   * Namespaced device-only module IDs mapped to their source files.
   */
  localModules: Record<string, { file: string }>;

  /** Every project source reachable from a device function entrypoint. */
  sourceFiles: string[];

  /** Placement-aware device schema inlined into the virtual registry. */
  embeddedSchema: EmbeddedGeneratedSchema;

  /** Hash of the current schema source bytes. */
  schemaSourceHash: string;

  /** Hash of the canonical function manifest. */
  manifestHash: string;

  /** Hash of the manifest plus every device source, used by the runtime identity. */
  moduleGraphHash: string;

  /**
   * Deterministic application artifact consumed by every runtime adapter.
   *
   * This is deliberately separate from the generated Convex contract: it describes executable
   * application code, not the package's durable store contract.
   */
  artifact: AppArtifact;

  /** Named exports that the generated immutable facade replaces for each local module. */
  localExports: Record<string, string[]>;

  /** Canonical function registrations included in the device artifact. */
  manifest: EmbeddedFunctionManifest;

  /** Convex modules that contributed nothing to the manifest, sorted by module id. */
  diagnostics: EmbeddedModuleDiagnostic[];
}

/** Placement at which an application function is available. */
export type FunctionPlacement = "replicated" | "remote";
/** Convex function category recorded in an embedded manifest. */
export type EmbeddedFunctionKind = "query" | "mutation" | "action";
/** Convex visibility recorded in an embedded manifest. */
export type EmbeddedFunctionVisibility = "public" | "internal";

/** One callable function registration in an {@link EmbeddedFunctionManifest}. */
export type EmbeddedFunctionManifestEntry = Registration;

/** Canonical device-callable function registrations, keyed by module and export name. */
export type EmbeddedFunctionManifest = Record<
  string,
  Record<string, EmbeddedFunctionManifestEntry>
>;

/** Immutable local-module export identity recorded in an application artifact. */
export interface LocalExportDescriptor {
  name: string;
  reference: string;
}

/**
 * One candidate setup entrypoint discovered from a real local registration.
 *
 * `closureHash` is the generated local module-graph identity the runtime stamps onto the exported
 * registration. It is discovered from local action semantics rather than export spelling.
 */
export interface LocalSetupDescriptor extends LocalExportDescriptor {
  closureHash: string;
}

/** Content-addressed application module included in an {@link AppArtifact}. */
export interface AppArtifactModule {
  contentHash: string;
  exports: LocalExportDescriptor[];
  id: string;
}

/**
 * The adapter-neutral description of application code that can run on a device.
 *
 * Every field is content addressed and canonically ordered. It intentionally has no checkout
 * path, timestamp, package version, or object identity, so Vite, Metro, the worker, and Expo can
 * all consume the same contract.
 */
export interface AppArtifact {
  artifactHash: string;
  executionHash: string;
  expectedBinding: { mobileContractId: string; storageContractId: string };
  modules: AppArtifactModule[];
  replicationHash: string;
  schemaHash: string;
  setups: LocalSetupDescriptor[];
}

const DEFAULT_CONVEX_DIR = "convex";
const DEFAULT_SCHEMA_PATH = "schema.ts";
const EMBEDDED_ENTRYPOINT_PATH = "embedded.ts";
const DEFAULT_GENERATED_PATH = "embedded.generated.ts";
const LOCAL_ENTRYPOINT = "@estifanos-sh/convex-embedded/local";
const SOURCE_EXTENSIONS = /\.(?:ts|tsx|mts|cts|js|jsx|mjs|cjs)$/;
const SYSTEM_MODULE_RE =
  /^(?:convex\.config|auth\.config|crons|http)\.(?:ts|tsx|mts|cts|js|jsx|mjs|cjs)$/;
const GENERATED_MODULE_RE = /^embedded\.generated\.(?:ts|tsx|mts|cts|js|jsx|mjs|cjs)$/;
const PROJECT_SOURCE_EXTENSIONS = [
  ".ts",
  ".tsx",
  ".mts",
  ".cts",
  ".js",
  ".jsx",
  ".mjs",
  ".cjs",
  ".json",
] as const;
const GENERATED_IDENTITY_PREFIX = "// @estifanos-sh/convex-embedded-generated ";

/**
 * Discovers Convex schema and function module files for embedded bundler adapters.
 *
 * @param input - Schema analysis plus optional project root, Convex directory, and schema path.
 * @returns Absolute schema path and Convex module IDs mapped to absolute source files.
 * @throws If the schema file cannot be found, the checked-in generated contract is stale,
 * or two source files produce the same Convex module ID.
 *
 * @example
 * ```ts
 * const { schemaPath, modules } = await createEmbeddedBundle({ analysis });
 * ```
 *
 * @public
 */
export async function createEmbeddedBundle(
  input: EmbeddedBundleInput,
): Promise<EmbeddedBundleResult> {
  return createEmbeddedBundleInner(input, true);
}

/**
 * Generates and atomically writes the checked-in embedded contract for an analyzed application.
 *
 * @param input Schema analysis and source-layout inputs.
 * @returns The generated source, destination path, and bundle.
 * @throws If sources cannot be scanned or the generated file cannot be replaced.
 */
export async function generateEmbedded(
  input: EmbeddedBundleInput,
): Promise<GenerateEmbeddedResult> {
  const bundle = await createEmbeddedBundleInner(input, false);
  const source = renderGenerated(bundle);
  await mkdir(path.dirname(bundle.generatedPath), { recursive: true });
  try {
    if ((await readFile(bundle.generatedPath, "utf8")) === source) {
      return { bundle, path: bundle.generatedPath, source };
    }
  } catch (error) {
    if (!missingFile(error)) throw error;
  }
  const temporary = `${bundle.generatedPath}.${process.pid}.tmp`;
  await writeFile(temporary, source, "utf8");
  await rename(temporary, bundle.generatedPath);
  return { bundle, path: bundle.generatedPath, source };
}

function missingFile(error: unknown): boolean {
  return error instanceof Error && "code" in error && error.code === "ENOENT";
}

async function createEmbeddedBundleInner(
  input: EmbeddedBundleInput,
  requireGenerated: boolean,
): Promise<EmbeddedBundleResult> {
  const root = path.resolve(input.root ?? process.cwd());
  const convexDir = resolveInputPath(root, input.convexDir ?? DEFAULT_CONVEX_DIR);
  const schemaPath = resolveInputPath(convexDir, input.schemaPath ?? DEFAULT_SCHEMA_PATH);
  const embeddedPath = resolveInputPath(convexDir, EMBEDDED_ENTRYPOINT_PATH);
  const generatedPath = resolveInputPath(convexDir, input.generatedPath ?? DEFAULT_GENERATED_PATH);
  const localDirs =
    input.local === undefined
      ? []
      : (Array.isArray(input.local) ? input.local : [input.local]).map((dir) =>
          resolveInputPath(root, dir),
        );
  for (const [index, localDir] of localDirs.entries()) {
    if (inside(localDir, convexDir) || inside(convexDir, localDir)) {
      throw new Error(
        `local function directory ${localDir} must live outside the Convex directory ${convexDir}`,
      );
    }
    for (const other of localDirs.slice(index + 1)) {
      if (inside(localDir, other) || inside(other, localDir)) {
        throw new Error(`local function directories ${localDir} and ${other} must not overlap`);
      }
    }
  }
  await assertSchemaFile(schemaPath);
  await assertEmbeddedEntrypoint(embeddedPath);
  const convexFiles = await listSourceFiles(convexDir);
  const sources = new Map<string, string>(
    await Promise.all(
      convexFiles.map(async (file): Promise<[string, string]> => [
        path.resolve(file),
        await readFile(file, "utf8"),
      ]),
    ),
  );
  const files = convexFiles.filter((file) => {
    const name = path.basename(file);
    return (
      path.resolve(file) !== generatedPath &&
      !SYSTEM_MODULE_RE.test(name) &&
      !GENERATED_MODULE_RE.test(name)
    );
  });
  const modules: Record<string, string> = {};
  const manifest: EmbeddedFunctionManifest = {};
  const seen = new Map<string, string>();
  const placementByFile = new Map<string, FunctionPlacement | "local" | "node">();
  const localModules = await readLocalModules(localDirs, sources, placementByFile);

  const resolver = await projectResolver(root);
  for (const file of convexFiles) {
    const resolved = path.resolve(file);
    const source = sources.get(resolved) ?? "";
    for (const [statement, , specifier] of source.matchAll(STATIC_IMPORT)) {
      if (specifier === undefined || /^(?:import|export)\s+type\b/.test(statement)) continue;
      if (specifier === LOCAL_ENTRYPOINT) {
        throw new Error(
          `Convex module ${file} must not import ${LOCAL_ENTRYPOINT}; device-only functions live under the bundler local directories`,
        );
      }
      if (localDirs.length === 0) continue;
      let target: string | undefined;
      try {
        target = resolveProjectImport(resolved, specifier, resolver);
      } catch {
        continue;
      }
      const checked = target === undefined ? undefined : path.normalize(target);
      if (checked !== undefined && localDirs.some((dir) => inside(checked, dir))) {
        throw new Error(
          `Convex module ${file} must not import device-only module ${target}; device-only code never deploys`,
        );
      }
    }
  }

  const scanned: string[] = [];
  for (const file of files) {
    const resolved = path.resolve(file);
    if (resolved === schemaPath || resolved === embeddedPath) continue;
    if (hasUseNodeDirective(sources.get(resolved) ?? "")) {
      placementByFile.set(resolved, "node");
      continue;
    }
    const moduleId = fileModuleId(convexDir, file);
    const existing = seen.get(moduleId);
    if (existing !== undefined) {
      throw new Error(`Duplicate Convex module id "${moduleId}" from "${existing}" and "${file}".`);
    }
    seen.set(moduleId, file);
    scanned.push(resolved);
  }
  const evaluated = await evaluate(root, scanned, generatedPath, resolver);
  const silent: Array<{ file: string; moduleId: string }> = [];
  for (const [file, failure] of evaluated.failures) {
    throw new Error(
      `Convex module ${fileModuleId(convexDir, file)} in ${file} failed to evaluate:\n${failure}`,
    );
  }
  for (const resolved of scanned) {
    const moduleId = fileModuleId(convexDir, resolved);
    const file = seen.get(moduleId) ?? resolved;
    const module = evaluated.modules.get(resolved);
    if (module === undefined) throw new Error(`Convex module ${resolved} was never evaluated`);
    const registrations = moduleRegistrations(moduleId, file, module);
    if (Object.keys(registrations).length === 0) {
      silent.push({ file: resolved, moduleId });
      continue;
    }
    if (moduleId === "local" || moduleId.startsWith("local/")) {
      throw new Error(
        `Convex module ${moduleId} uses the reserved local/ function namespace; move it outside convex/local`,
      );
    }
    if ((path.basename(file).match(/\./g) ?? []).length > 1) {
      throw new Error(
        `Convex module ${moduleId} in ${file} contains multiple dots, which the Convex CLI silently skips; rename the module`,
      );
    }
    const placements = new Set(Object.values(registrations).map((entry) => entry.placement));
    const [placement] = placements;
    if (placement === undefined || placements.size !== 1) {
      const mixed = Object.entries(registrations)
        .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
        .map(([name, entry]) => `${name} is ${entry.placement}`);
      throw new Error(
        `Convex module ${moduleId} in ${file} mixes embedded function placements: ${mixed.join(", ")}`,
      );
    }
    placementByFile.set(resolved, placement);
    manifest[moduleId] = registrations;
    if (placement !== "remote") modules[moduleId] = file;
  }
  for (const [file, module] of evaluated.modules) {
    if (placementByFile.has(file) || scanned.includes(file)) continue;
    const placements = new Set(Object.values(module.registrations).map((entry) => entry.placement));
    const [placement] = placements;
    if (placement !== undefined && placements.size === 1) placementByFile.set(file, placement);
  }

  const sourceFiles = new Set<string>();
  const entrypoints = [
    ...Object.values(modules),
    ...Object.values(localModules).map((module) => module.file),
  ];
  for (const file of entrypoints) {
    await readDeviceImportGraph({
      entry: path.resolve(file),
      generatedPath,
      placementByFile,
      resolver,
      root,
      sources,
      visited: sourceFiles,
    });
  }

  const diagnostics: EmbeddedModuleDiagnostic[] = silent
    .filter((module) => !sourceFiles.has(module.file))
    .map((module): EmbeddedModuleDiagnostic => ({
      code: "no-registrations",
      exports: [...(evaluated.modules.get(module.file)?.exports ?? [])].sort(),
      file: module.file,
      moduleId: module.moduleId,
    }))
    .sort((left, right) =>
      left.moduleId < right.moduleId ? -1 : left.moduleId > right.moduleId ? 1 : 0,
    );

  const schemaSourceHash = hashBytes(
    sources.get(schemaPath) ?? (await readFile(schemaPath, "utf8")),
  );
  const manifestHash = hashJson(manifest);
  if (requireGenerated) {
    await assertGeneratedFile(generatedPath, { manifestHash, schemaSourceHash });
  }
  const graph = [...sourceFiles].sort();
  const localModuleByFile = new Map(
    Object.entries(localModules).map(([moduleId, module]) => [
      path.normalize(module.file),
      moduleId,
    ]),
  );
  const localExports: Record<string, string[]> = {};
  for (const [moduleId, module] of Object.entries(localModules).sort(([left], [right]) =>
    left < right ? -1 : left > right ? 1 : 0,
  )) {
    const source = sources.get(path.normalize(module.file)) ?? "";
    localExports[moduleId] = readLocalExportNames(source).map(([name]) => name);
  }
  const localSetups = readLocalSetupDescriptors(localModules, sources);
  const artifactModules = graph.map((file) => {
    const checked = path.normalize(file);
    const localModuleId = localModuleByFile.get(checked);
    const id =
      localModuleId === undefined
        ? `app/${posixPath(path.relative(root, checked))}`
        : localModuleId;
    const exports = (localModuleId === undefined ? [] : (localExports[localModuleId] ?? [])).map(
      (name) => ({ name, reference: `${localModuleId}:${name}` }),
    );
    const source = sources.get(checked);
    if (source === undefined) throw new Error(`Convex source ${checked} was never read`);
    return { contentHash: hashBytes(source), exports, id };
  });
  const executionHash = hashJson({ manifest, modules: artifactModules });
  const schemaHash = generatedSchema(input.analysis).runtimeStoreSchema.hash;
  if (schemaHash === undefined) {
    throw new Error("Embedded application artifact requires a generated runtime schema hash");
  }
  const setups = [...localSetups]
    .flatMap(([moduleId, exports]) =>
      [...exports].map((name) => ({
        closureHash: executionHash,
        name,
        reference: `${moduleId}:${name}`,
      })),
    )
    .sort((left, right) =>
      left.reference < right.reference ? -1 : left.reference > right.reference ? 1 : 0,
    );
  const artifactWithoutHash = {
    executionHash,
    expectedBinding: {
      mobileContractId: CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
      storageContractId: CURRENT_STORAGE_BINDING_CONTRACT_ID,
    },
    modules: artifactModules,
    replicationHash: manifestHash,
    schemaHash,
    setups,
  };
  const artifact: AppArtifact = {
    ...artifactWithoutHash,
    artifactHash: hashJson(artifactWithoutHash),
  };

  return {
    diagnostics,
    embeddedSchema: generatedSchema(input.analysis),
    generatedPath,
    localModules,
    manifest,
    manifestHash,
    artifact,
    localExports,
    moduleGraphHash: executionHash,
    modules,
    schemaPath,
    schemaSourceHash,
    sourceFiles: graph,
  };
}

/**
 * The embedded registrations a module exports. A module registers every function through the
 * embedded builders or none of them: one that also exports a Convex function registered some
 * other way has lost track of what runs where.
 */
function moduleRegistrations(
  moduleId: string,
  file: string,
  module: EvaluatedModule,
): Record<string, EmbeddedFunctionManifestEntry> {
  const registered = Object.keys(module.registrations);
  if (registered.length > 0 && module.plain.length > 0) {
    throw new Error(
      `Convex module ${moduleId} in ${file} registers ${registered.join(", ")} through replicated or remote but ${module.plain.join(", ")} through neither; register every function of a module through the embedded builders`,
    );
  }
  return module.registrations;
}

const LOCAL_STAR_EXPORT = /\bexport\s*\*(?:\s+as\s+[$A-Z_a-z][$\w]*)?\s+from\b/;
const LOCAL_NAMED_REEXPORT = /export\s*\{([^}]*)\}\s*from\s*(["'])([^"']+)\2/g;

async function readLocalModules(
  localDirs: string[],
  sources: Map<string, string>,
  placementByFile: Map<string, FunctionPlacement | "local" | "node">,
): Promise<EmbeddedBundleResult["localModules"]> {
  const localModules: EmbeddedBundleResult["localModules"] = {};
  for (const localDir of localDirs) {
    for (const file of await listSourceFiles(localDir)) {
      const resolved = path.resolve(file);
      sources.set(resolved, await readFile(file, "utf8"));
      placementByFile.set(resolved, "local");
      const moduleId = `local/${fileModuleId(localDir, file)}`;
      assertLocalFacadeExports(moduleId, sources.get(resolved) ?? "");
      const existing = localModules[moduleId];
      if (existing !== undefined) {
        throw new Error(
          `Duplicate local module id "${moduleId}" from "${existing.file}" and "${resolved}".`,
        );
      }
      localModules[moduleId] = { file: resolved };
    }
  }
  return localModules;
}

function assertLocalFacadeExports(moduleId: string, source: string): void {
  if (LOCAL_STAR_EXPORT.test(maskCommentsAndStrings(source))) {
    throw new Error(
      `device-only module ${moduleId} uses export *; generated local facades require named re-exports so setup references remain immutable`,
    );
  }
}

function readLocalSetupDescriptors(
  localModules: EmbeddedBundleResult["localModules"],
  sources: ReadonlyMap<string, string>,
): Map<string, Set<string>> {
  const modules = new Map(
    Object.entries(localModules).map(([moduleId, module]) => [
      moduleId,
      { file: path.normalize(module.file), source: sources.get(path.normalize(module.file)) ?? "" },
    ]),
  );
  const moduleByFile = new Map([...modules].map(([moduleId, module]) => [module.file, moduleId]));
  const cache = new Map<string, Set<string>>();
  const reading = new Set<string>();
  const readModule = (moduleId: string): Set<string> => {
    const cached = cache.get(moduleId);
    if (cached !== undefined) return cached;
    if (reading.has(moduleId)) {
      throw new Error(`device-only setup exports contain a cycle at ${moduleId}`);
    }
    const module = modules.get(moduleId);
    if (module === undefined) return new Set();
    reading.add(moduleId);
    const exported = new Set<string>();
    const setupBindings = readLocalSetupBindings(module.source);
    for (const [name, binding] of readLocalExportNames(module.source)) {
      if (setupBindings.has(binding)) exported.add(name);
    }
    for (const reexport of readLocalNamedReexports(module.source)) {
      const target = resolveLocalReexport(module.file, reexport.specifier, moduleByFile);
      if (target === undefined) continue;
      const targetExports = readModule(target);
      for (const [sourceName, exportedName] of reexport.names) {
        if (targetExports.has(sourceName)) exported.add(exportedName);
      }
    }
    reading.delete(moduleId);
    cache.set(moduleId, exported);
    return exported;
  };
  return new Map([...modules.keys()].sort().map((moduleId) => [moduleId, readModule(moduleId)]));
}

function readLocalSetupBindings(source: string): Set<string> {
  const code = maskAmbientDeclarations(maskCommentsAndStrings(source));
  const bindings = new Set<string>();
  for (const match of code.matchAll(LOCAL_VARIABLE_EXPORT)) {
    const declarators = code.slice(match.index + match[0].length);
    const end = indexOfTopLevel(declarators, ";");
    for (const declarator of splitTopLevel(end === -1 ? declarators : declarators.slice(0, end))) {
      const equals = indexOfTopLevel(declarator, "=");
      if (equals === -1) continue;
      const name = declarator.slice(0, equals).trim();
      if (!IDENTIFIER.test(name)) continue;
      if (localInternalAction(declarator.slice(equals + 1))) bindings.add(name);
    }
  }
  return bindings;
}

function localInternalAction(expression: string): boolean {
  const marker = ".internalAction";
  const markerIndex = expression.indexOf(marker);
  if (markerIndex === -1 || !/\.\s*internalAction\s*\(/.test(expression)) return false;
  const receiver = expression.slice(0, markerIndex).replaceAll(/\s/g, "");
  return receiver === "local";
}

function readLocalNamedReexports(
  source: string,
): Array<{ names: Array<[source: string, exported: string]>; specifier: string }> {
  const code = maskCommentsAndStrings(source);
  const reexports = [];
  for (const match of source.matchAll(LOCAL_NAMED_REEXPORT)) {
    const [, clauses, , specifier] = match;
    if (clauses === undefined || specifier === undefined) continue;
    if (!code.startsWith("export", match.index)) continue;
    const names: Array<[string, string]> = [];
    for (const clause of clauses.split(",")) {
      const trimmed = clause.trim();
      const alias = LOCAL_EXPORT_ALIAS.exec(trimmed);
      const sourceName = alias?.[1] ?? trimmed;
      const exportedName = alias?.[2] ?? trimmed;
      if (!IDENTIFIER.test(sourceName) || !IDENTIFIER.test(exportedName)) continue;
      names.push([sourceName, exportedName]);
    }
    reexports.push({ names, specifier });
  }
  return reexports;
}

function resolveLocalReexport(
  importer: string,
  specifier: string,
  moduleByFile: ReadonlyMap<string, string>,
): string | undefined {
  if (!specifier.startsWith(".") && !path.isAbsolute(specifier)) return undefined;
  const file = sourcePath(path.resolve(path.dirname(importer), specifier));
  return file === undefined ? undefined : moduleByFile.get(path.normalize(file));
}

const STATIC_IMPORT =
  /(?:\b(?:import|export)\s+(?:[^"']*?\s+from\s+)?|\bimport\s*\()(["'])([^"']+)\1/g;

async function readDeviceImportGraph(options: {
  entry: string;
  generatedPath: string;
  sources: Map<string, string>;
  placementByFile: Map<string, FunctionPlacement | "local" | "node">;
  resolver: ProjectResolver;
  root: string;
  visited: Set<string>;
}): Promise<void> {
  const { entry, generatedPath, placementByFile, resolver, root, sources, visited } = options;
  const visit = async (file: string): Promise<void> => {
    if (visited.has(file)) return;
    visited.add(file);
    const source = await readProjectSource(file, sources);
    for (const match of source.matchAll(STATIC_IMPORT)) {
      const specifier = match[2];
      if (!specifier) continue;
      if (generatedImport(file, specifier, generatedPath)) continue;
      const target = resolveProjectImport(file, specifier, resolver);
      if (target === undefined) continue;
      if (target === generatedPath) continue;
      let placement = placementByFile.get(target);
      if (
        placement === undefined &&
        hasUseNodeDirective(await readProjectSource(target, sources))
      ) {
        placement = "node";
        placementByFile.set(target, placement);
      }
      if (placement === "remote" || placement === "node") {
        throw new Error(
          `device function ${posixPath(path.relative(root, entry))} imports ${
            placement === "node" ? "a Node-only" : "a remote"
          } module: ${target}`,
        );
      }
      await visit(target);
    }
  };
  await visit(entry);
}

function generatedImport(importer: string, specifier: string, generatedPath: string): boolean {
  if (!specifier.startsWith(".") && !path.isAbsolute(specifier)) return false;
  const base = path.resolve(path.dirname(importer), specifier);
  if (base === generatedPath) return true;
  if (base.replace(/\.[^.]+$/, "") === generatedPath.replace(/\.[^.]+$/, "")) return true;
  return PROJECT_SOURCE_EXTENSIONS.some((extension) => `${base}${extension}` === generatedPath);
}

async function assertGeneratedFile(
  file: string,
  expected: { manifestHash: string; schemaSourceHash: string },
): Promise<void> {
  let source: string;
  try {
    if (!(await stat(file)).isFile()) throw new Error("not a file");
    source = await readFile(file, "utf8");
  } catch {
    throw new Error(
      `Could not find generated Embedded contract at ${file}. Regenerate it with your configured @estifanos-sh/convex-embedded bundler adapter before building.`,
    );
  }
  const firstLine = source.split(/\r?\n/, 1)[0] ?? "";
  if (!firstLine.startsWith(GENERATED_IDENTITY_PREFIX)) {
    throw new Error(
      `Generated Embedded contract at ${file} has no verifiable identity; regenerate it with your configured @estifanos-sh/convex-embedded bundler adapter.`,
    );
  }
  let identity: unknown;
  try {
    identity = JSON.parse(firstLine.slice(GENERATED_IDENTITY_PREFIX.length));
  } catch {
    throw new Error(
      `Generated Embedded contract at ${file} has an invalid identity; regenerate it with your configured @estifanos-sh/convex-embedded bundler adapter.`,
    );
  }
  const generated = generatedIdentity(identity);
  if (generated === undefined) {
    throw new Error(
      `Generated Embedded contract at ${file} has an invalid identity; regenerate it with your configured @estifanos-sh/convex-embedded bundler adapter.`,
    );
  }
  if (generated.schemaSourceHash !== expected.schemaSourceHash) {
    throw new Error(
      `Generated Embedded contract at ${file} is stale for the current schema source; regenerate it with your configured @estifanos-sh/convex-embedded bundler adapter.`,
    );
  }
  if (generated.manifestHash !== expected.manifestHash) {
    throw new Error(
      `Generated Embedded contract at ${file} is stale for the current function manifest; regenerate it with your configured @estifanos-sh/convex-embedded bundler adapter.`,
    );
  }
}

/** The identity a generated contract carries, or `undefined` when its shape is not one. */
function generatedIdentity(value: unknown): EmbeddedGeneratedIdentity | undefined {
  if (
    typeof value !== "object" ||
    value === null ||
    !("manifestHash" in value && "schemaSourceHash" in value) ||
    typeof value.manifestHash !== "string" ||
    typeof value.schemaSourceHash !== "string"
  )
    return undefined;
  return { manifestHash: value.manifestHash, schemaSourceHash: value.schemaSourceHash };
}

/**
 * Converts a file path under `convexDir` into a canonical Convex module ID.
 *
 * @param convexDir - Absolute or relative Convex source directory.
 * @param filePath - Source file path inside `convexDir`.
 * @returns Convex module ID without the TypeScript extension.
 *
 * @public
 */
export function fileModuleId(convexDir: string, filePath: string): string {
  return posixPath(path.relative(convexDir, filePath)).replace(/\.[^.]+$/, "");
}

function resolveInputPath(root: string, value: string): string {
  return path.resolve(path.isAbsolute(value) ? value : path.join(root, value));
}

async function listSourceFiles(root: string): Promise<string[]> {
  let entries: Dirent[];
  try {
    entries = await readdir(root, { withFileTypes: true });
  } catch {
    return [];
  }

  const files = await Promise.all(
    entries.map(async (entry): Promise<string[]> => {
      const next = path.join(root, entry.name);
      if (entry.isDirectory()) return entry.name === "_generated" ? [] : listSourceFiles(next);
      const source =
        entry.isFile() &&
        SOURCE_EXTENSIONS.test(entry.name) &&
        !/\.d\.(?:ts|mts|cts)$/.test(entry.name);
      return source ? [next] : [];
    }),
  );
  return files.flat().sort();
}

function posixPath(value: string): string {
  return value.split(path.sep).join("/");
}

async function assertSchemaFile(schemaPath: string): Promise<void> {
  try {
    const schema = await stat(schemaPath);
    if (schema.isFile()) return;
  } catch {}
  throw new Error(`Could not find Convex schema at ${schemaPath}`);
}

async function assertEmbeddedEntrypoint(embeddedPath: string): Promise<void> {
  try {
    const entrypoint = await stat(embeddedPath);
    if (entrypoint.isFile()) return;
  } catch {}
  throw new Error(
    `Could not find Convex embedded entrypoint at ${embeddedPath}. Create convex/embedded.ts and export pull and push.`,
  );
}

async function projectResolver(root: string): Promise<ProjectResolver> {
  const configPath = path.join(root, "tsconfig.json");
  let compilerOptions: Record<string, unknown>;
  try {
    const config = record(JSON.parse(stripJsonComments(await readFile(configPath, "utf8"))));
    compilerOptions = record(config?.compilerOptions) ?? {};
  } catch {
    return { paths: [] };
  }
  const baseUrl =
    typeof compilerOptions.baseUrl === "string"
      ? path.resolve(path.dirname(configPath), compilerOptions.baseUrl)
      : path.dirname(configPath);
  const paths =
    typeof compilerOptions.paths === "object" && compilerOptions.paths !== null
      ? Object.entries(compilerOptions.paths).flatMap(([pattern, targets]) =>
          Array.isArray(targets) && targets.every((target) => typeof target === "string")
            ? [{ pattern, targets: targets.map((target) => path.resolve(baseUrl, target)) }]
            : [],
        )
      : [];
  return { baseUrl, paths };
}

function resolveProjectImport(
  importer: string,
  specifier: string,
  resolver: ProjectResolver,
): string | undefined {
  const { covered, file } = projectImport(importer, specifier, resolver);
  if (covered && file === undefined) {
    throw new Error(
      `Could not resolve project import ${JSON.stringify(specifier)} from ${importer}`,
    );
  }
  return file;
}

async function readProjectSource(file: string, sources: Map<string, string>): Promise<string> {
  const existing = sources.get(file);
  if (existing !== undefined) return existing;
  const source = await readFile(file, "utf8");
  sources.set(file, source);
  return source;
}

function hashBytes(bytes: string | Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex").slice(0, 16);
}

function hashJson(value: unknown): string {
  return hashBytes(JSON.stringify(value));
}
