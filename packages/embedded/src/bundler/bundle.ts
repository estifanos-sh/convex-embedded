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
import type { DisclosureMap } from "../schema/disclosure";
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
export interface EmbeddedFunctionManifestEntry {
  kind: EmbeddedFunctionKind;
  placement: FunctionPlacement;
  visibility: EmbeddedFunctionVisibility;
  merge?: DisclosureMap;
}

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

  const resolver = await createProjectResolver(root);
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
        target = await resolveProjectImport(resolved, specifier, resolver);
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

  const moduleGraph = createModuleGraph({
    convexDir,
    modules: new Set(
      files
        .map((file) => path.resolve(file))
        .filter((file) => file !== schemaPath && file !== embeddedPath),
    ),
    resolver,
    sources,
  });
  const silent: Array<{ file: string; moduleId: string }> = [];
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
    const { origins, registrations } = await readModuleRegistrations(moduleGraph, resolved);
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
        .map(([name, entry]) => `${name} is ${entry.placement} from ${origins.get(name)}`);
      throw new Error(
        `Convex module ${moduleId} in ${file} mixes embedded function placements: ${mixed.join(", ")}`,
      );
    }
    placementByFile.set(resolved, placement);
    for (const origin of origins.values()) {
      if (origin !== resolved) placementByFile.set(origin, placement);
    }
    seen.set(moduleId, file);
    manifest[moduleId] = registrations;
    if (placement !== "remote") modules[moduleId] = file;
  }

  const sourceFiles = new Set<string>();
  const entrypoints = [
    ...Object.values(modules),
    ...Object.values(localModules).map((module) => module.file),
  ];
  for (const file of entrypoints) {
    await readDeviceImportGraph({
      convexDir,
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
      exports: readLocalExportNames(sources.get(module.file) ?? "").map(([name]) => name),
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
  const base = path.resolve(path.dirname(importer), specifier);
  const candidates = [
    base,
    ...PROJECT_SOURCE_EXTENSIONS.map((extension) => `${base}${extension}`),
    ...PROJECT_SOURCE_EXTENSIONS.map((extension) => path.join(base, `index${extension}`)),
  ];
  for (const candidate of candidates) {
    const moduleId = moduleByFile.get(path.normalize(candidate));
    if (moduleId !== undefined) return moduleId;
  }
  return undefined;
}

const STATIC_IMPORT =
  /(?:\b(?:import|export)\s+(?:[^"']*?\s+from\s+)?|\bimport\s*\()(["'])([^"']+)\1/g;

interface ProjectResolver {
  baseUrl?: string;
  paths: Array<{ pattern: string; targets: string[] }>;
  /** Candidate path to source file for the lifetime of one scan. */
  resolved: Map<string, string | undefined>;
}

async function readDeviceImportGraph(options: {
  convexDir: string;
  entry: string;
  generatedPath: string;
  sources: Map<string, string>;
  placementByFile: Map<string, FunctionPlacement | "local" | "node">;
  resolver: ProjectResolver;
  root: string;
  visited: Set<string>;
}): Promise<void> {
  const { convexDir, entry, generatedPath, placementByFile, resolver, root, sources, visited } =
    options;
  const visit = async (file: string): Promise<void> => {
    if (visited.has(file)) return;
    visited.add(file);
    const source = await readProjectSource(file, sources);
    for (const match of source.matchAll(STATIC_IMPORT)) {
      const specifier = match[2];
      if (!specifier) continue;
      if (generatedImport(file, specifier, generatedPath)) continue;
      const target = await resolveProjectImport(file, specifier, resolver);
      if (target === undefined) continue;
      if (target === generatedPath) continue;
      let placement = placementByFile.get(target);
      if (placement === undefined) {
        const targetSource = await readProjectSource(target, sources);
        if (hasUseNodeDirective(targetSource)) {
          placement = "node";
        } else if (inside(target, convexDir)) {
          const moduleId = posixPath(path.relative(root, target)).replace(/\.[^.]+$/, "");
          const registrations = readCanonicalRegistrations(moduleId, target, targetSource);
          const placements = new Set(Object.values(registrations).map((entry) => entry.placement));
          if (placements.size > 1) {
            throw new Error(`Convex module ${moduleId} mixes embedded function placements`);
          }
          placement = placements.values().next().value;
        }
        if (placement !== undefined) placementByFile.set(target, placement);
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

const CANONICAL_REGISTRATION =
  /export\s+const\s+([$A-Z_a-z][$\w]*)\s*=\s*(replicated|remote)\.(query|mutation|action|internalQuery|internalMutation|internalAction)\s*\(/g;
const EMBEDDED_REGISTRATION_LIKE =
  /export\s+const\s+([$A-Z_a-z][$\w]*)(?:\s*:[^=;\n]+)?\s*=\s*(?:\(\s*)*[$A-Z_a-z][$\w]*(?:\s*\.\s*[A-Za-z_$][\w$]*){0,2}\s*\.\s*(?:query|mutation|action|internalQuery|internalMutation|internalAction)(?:\s*\))*\s*\(/g;
const DIRECT_REGISTRATION =
  /export\s+const\s+([$A-Z_a-z][$\w]*)(?:\s*:[^=;\n]+)?\s*=\s*(?:\(\s*)*(?:query|mutation|internalQuery|internalMutation)(?:\s*\))*\s*\(/g;
const PLACEMENT_BUILDER_REFERENCE =
  /\b(?:replicated|remote)\s*\.\s*(?:query|mutation|action|internalQuery|internalMutation|internalAction)\b/g;
/**
 * A registration of several functions at once, destructured from what one builder hands out:
 * the pair `replicated.doc(table, field, …)` serves one collaborative document field, and
 * `revisions(table)` the five revision functions of one table.
 */
const SET_REGISTRATION =
  /export\s+const\s*\{([^}]*)\}\s*=\s*(replicated\s*\.\s*doc|revisions)\s*\(/g;
const REVISION_FUNCTIONS: Record<string, EmbeddedFunctionManifestEntry> = {
  create: { kind: "mutation", placement: "remote", visibility: "public" },
  get: { kind: "query", placement: "remote", visibility: "public" },
  list: { kind: "query", placement: "remote", visibility: "public" },
  restore: { kind: "mutation", placement: "remote", visibility: "public" },
  remove: { kind: "mutation", placement: "remote", visibility: "public" },
};
const LOCAL_BUILDER_REFERENCE =
  /\bembedded\s*\.\s*local\s*\.\s*(?:query|mutation|action|internalQuery|internalMutation|internalAction)\b/;
const PLACEMENT_IMPORT = /import\s*\{([^}]*)\}\s*from\s*(["'])([^"']+)\2/g;
const PLACEMENT_MODULE = /\/embedded(?:\.[cm]?[jt]s)?$/;

function findCallEnd(code: string, start: number): number {
  let depth = 1;
  for (let index = start; index < code.length; index += 1) {
    if (code[index] === "(") depth += 1;
    else if (code[index] === ")" && --depth === 0) return index;
  }
  return code.length;
}

function readCanonicalDisclosure(args: string): DisclosureMap | undefined {
  const object = /(?:^|[,\s])merge\s*:\s*\{([^{}]*)\}/s.exec(args)?.[1];
  if (object === undefined) return undefined;
  const disclosure: Record<string, readonly string[]> = {};
  for (const [, table, fields] of object.matchAll(/([$A-Z_a-z][$\w]*)\s*:\s*\[([^\]]*)\]/g)) {
    if (table === undefined || fields === undefined) continue;
    const selected = [...fields.matchAll(/["']([^"']+)["']/g)].flatMap(([, name]) =>
      name === undefined ? [] : [name],
    );
    disclosure[table] = [...new Set(selected)].sort();
  }
  return Object.fromEntries(
    Object.entries(disclosure).sort(([left], [right]) => left.localeCompare(right)),
  );
}

function readCanonicalEntries(source: string): Record<string, EmbeddedFunctionManifestEntry> {
  const code = maskCommentsAndStrings(source);
  const imported = readPlacementImports(source, code);
  const entries: Record<string, EmbeddedFunctionManifestEntry> = {};
  for (const match of code.matchAll(SET_REGISTRATION)) {
    const [, names, builder] = match;
    if (!names || !builder) continue;
    const exported = names
      .split(",")
      .map((name) => name.trim())
      .filter((name) => name.length > 0);
    if (exported.some((name) => !/^[$A-Z_a-z][$\w]*$/.test(name))) {
      throw new Error(
        `a destructured embedded registration exports each function under the name its builder gives it; ${names.trim()} renames one`,
      );
    }
    const argsStart = (match.index ?? 0) + match[0].length;
    const args = source.slice(argsStart, findCallEnd(code, argsStart));
    const literals = [...args.matchAll(/["']([^"']+)["']/g)].map((literal) => literal[1]!);
    if (builder.startsWith("replicated")) {
      if (!imported.has("replicated")) continue;
      const [table, field] = literals;
      if (table === undefined || field === undefined) {
        throw new Error("replicated.doc names its table and field as string literals");
      }
      const served: Record<string, EmbeddedFunctionManifestEntry> = {
        [field]: {
          kind: "query",
          placement: "replicated",
          visibility: "public",
          merge: { [table]: [] },
        },
        [`${field}Apply`]: {
          kind: "mutation",
          placement: "replicated",
          visibility: "public",
          merge: { [table]: [] },
        },
      };
      for (const name of exported) {
        const entry = served[name];
        if (entry === undefined) {
          throw new Error(
            `replicated.doc("${table}", "${field}") hands out ${field} and ${field}Apply; it does not hand out ${name}`,
          );
        }
        entries[name] = entry;
      }
      continue;
    }
    if (!imported.has("revisions")) continue;
    for (const name of exported) {
      const entry = REVISION_FUNCTIONS[name];
      if (entry === undefined) {
        throw new Error(
          `revisions() hands out ${Object.keys(REVISION_FUNCTIONS).join(", ")}; it does not hand out ${name}`,
        );
      }
      entries[name] = entry;
    }
  }
  for (const match of code.matchAll(CANONICAL_REGISTRATION)) {
    const [, name, named, builder] = match;
    const placement = importedPlacement(imported, named);
    if (!name || !builder || placement === undefined) continue;
    const argsStart = (match.index ?? 0) + match[0].length;
    const args = source.slice(argsStart, findCallEnd(code, argsStart));
    const disclosure = readCanonicalDisclosure(args);
    entries[name] = {
      kind:
        builder.endsWith("Query") || builder === "query"
          ? "query"
          : builder.endsWith("Action") || builder === "action"
            ? "action"
            : "mutation",
      placement,
      visibility: builder.startsWith("internal") ? "internal" : "public",
      ...(disclosure === undefined ? {} : { merge: disclosure }),
    };
  }
  return entries;
}

function readCanonicalRegistrations(
  moduleId: string,
  file: string,
  source: string,
): Record<string, EmbeddedFunctionManifestEntry> {
  const code = maskCommentsAndStrings(source);
  if (LOCAL_BUILDER_REFERENCE.test(code)) {
    throw new Error(
      "embedded.local builders were removed; define device-only functions under one of the plugin's configured local roots and import local from the generated Embedded contract",
    );
  }
  const entries = readCanonicalEntries(source);
  for (const [name, entry] of Object.entries(entries)) {
    if (entry.placement === "replicated" && entry.kind === "action") {
      throw new Error(
        `function ${moduleId}:${name} in ${file} cannot register a replicated action; actions are remote`,
      );
    }
  }
  const canonicalNames = new Set(Object.keys(entries));
  for (const match of code.matchAll(EMBEDDED_REGISTRATION_LIKE)) {
    const name = match[1];
    if (name && !canonicalNames.has(name)) {
      throw new Error(
        `function ${moduleId}:${name} in ${file} must use a canonical replicated.<builder> or remote.<builder> registration imported from the Convex embedded module`,
      );
    }
  }
  for (const match of code.matchAll(DIRECT_REGISTRATION)) {
    const name = match[1];
    throw new Error(
      `function ${moduleId}:${name ?? "unknown"} in ${file} must use a canonical replicated.<builder> or remote.<builder> registration imported from the Convex embedded module`,
    );
  }
  const placementReferences = [...code.matchAll(PLACEMENT_BUILDER_REFERENCE)].length;
  const registrations = [...code.matchAll(CANONICAL_REGISTRATION)].length;
  if (placementReferences !== registrations) {
    throw new Error(
      `function module ${moduleId} in ${file} must call each <placement>.<builder> directly from its exported canonical registration`,
    );
  }
  return entries;
}

type PlacementImport = FunctionPlacement | "revisions";

function readPlacementImports(source: string, code: string): Set<PlacementImport> {
  const placements = new Set<PlacementImport>();
  for (const match of source.matchAll(PLACEMENT_IMPORT)) {
    const [, clauses, , specifier] = match;
    if (clauses === undefined || specifier === undefined) continue;
    if (!code.startsWith("import", match.index) || !PLACEMENT_MODULE.test(specifier)) continue;
    for (const clause of clauses.split(",")) {
      const name = clause.trim();
      if (name === "replicated" || name === "remote" || name === "revisions") placements.add(name);
    }
  }
  return placements;
}

/** The placement a registration named, when it is one this file imported. */
const importedPlacement = (
  imported: ReadonlySet<PlacementImport>,
  name: string | undefined,
): FunctionPlacement | undefined =>
  name === "replicated" || name === "remote" ? (imported.has(name) ? name : undefined) : undefined;

const MODULE_STAR_REEXPORT = /export\s*\*\s*from\s*(["'])([^"']+)\1/g;
const MODULE_NAMESPACE_REEXPORT =
  /export\s*\*\s*as\s+([$A-Z_a-z][$\w]*)\s*from\s*(["'])([^"']+)\2/g;
const MODULE_NAMED_REEXPORT = /export\s*\{([^}]*)\}\s*from\s*(["'])([^"']+)\2/g;

type ModuleReexport =
  | { kind: "named"; names: Array<[source: string, exported: string]>; specifier: string }
  | { kind: "namespace"; name: string; specifier: string }
  | { kind: "star"; specifier: string };

function readModuleReexports(source: string): ModuleReexport[] {
  const code = maskCommentsAndStrings(source);
  const reexports: ModuleReexport[] = [];
  for (const match of source.matchAll(MODULE_STAR_REEXPORT)) {
    const [, , specifier] = match;
    if (specifier === undefined || !code.startsWith("export", match.index)) continue;
    reexports.push({ kind: "star", specifier });
  }
  for (const match of source.matchAll(MODULE_NAMESPACE_REEXPORT)) {
    const [, name, , specifier] = match;
    if (name === undefined || specifier === undefined) continue;
    if (!code.startsWith("export", match.index)) continue;
    if (name === "default" || !IDENTIFIER.test(name)) continue;
    reexports.push({ kind: "namespace", name, specifier });
  }
  for (const match of source.matchAll(MODULE_NAMED_REEXPORT)) {
    const [, clauses, , specifier] = match;
    if (clauses === undefined || specifier === undefined) continue;
    if (!code.startsWith("export", match.index)) continue;
    const names: Array<[string, string]> = [];
    for (const clause of clauses.split(",")) {
      const trimmed = clause.trim();
      if (trimmed === "" || /^type\s/.test(trimmed)) continue;
      const alias = LOCAL_EXPORT_ALIAS.exec(trimmed);
      const sourceName = alias?.[1] ?? trimmed;
      const exported = alias?.[2] ?? trimmed;
      if (exported === "default" || !IDENTIFIER.test(sourceName) || !IDENTIFIER.test(exported)) {
        continue;
      }
      names.push([sourceName, exported]);
    }
    reexports.push({ kind: "named", names, specifier });
  }
  return reexports;
}

interface ModuleNameBinding {
  entry?: EmbeddedFunctionManifestEntry;
  /** `${file}\0${ownName}` for every definition this name resolves to. */
  provenance: Set<string>;
}

interface ModuleNameMaps {
  explicit: Map<string, ModuleNameBinding>;
  star: Map<string, ModuleNameBinding>;
}

interface ModuleNode {
  entries: Record<string, EmbeddedFunctionManifestEntry>;
  named: Array<{ names: Array<[string, string]>; target?: string }>;
  namespaces: Array<{ name: string; provenance: string }>;
  own: Map<string, ModuleNameBinding>;
  stars: Array<{ target?: string }>;
}

interface ModuleGraph {
  convexDir: string;
  /** Convex module files the refusing reader owns; anything else inside `convexDir` is excluded. */
  modules: Set<string>;
  nodes: Map<string, ModuleNode>;
  resolver: ProjectResolver;
  settled: boolean;
  sources: Map<string, string>;
  states: Map<string, ModuleNameMaps>;
}

function createModuleGraph(options: {
  convexDir: string;
  modules: Set<string>;
  resolver: ProjectResolver;
  sources: Map<string, string>;
}): ModuleGraph {
  return {
    convexDir: options.convexDir,
    modules: options.modules,
    nodes: new Map(),
    resolver: options.resolver,
    settled: true,
    sources: options.sources,
    states: new Map(),
  };
}

async function resolveReexportTarget(
  graph: ModuleGraph,
  file: string,
  specifier: string,
): Promise<string | undefined> {
  const convex = inside(file, graph.convexDir);
  let target: string | undefined;
  try {
    target = await resolveProjectImport(file, specifier, graph.resolver);
  } catch (error) {
    if (!convex) return undefined;
    throw error;
  }
  if (target === undefined) {
    if (!convex) return undefined;
    throw new Error(
      `Convex module ${fileModuleId(graph.convexDir, file)} in ${file} re-exports from package specifier ${JSON.stringify(
        specifier,
      )}; re-export from a relative path or a tsconfig "paths" alias so its registrations can be read`,
    );
  }
  const resolved = path.normalize(target);
  if (inside(resolved, graph.convexDir)) {
    const targetSource = await readProjectSource(resolved, graph.sources);
    if (hasUseNodeDirective(targetSource)) {
      throw new Error(
        `Convex module ${fileModuleId(graph.convexDir, file)} in ${file} re-exports from Node-only module ${resolved}; a "use node" module carries no embedded registrations`,
      );
    }
  }
  return resolved;
}

async function readModuleNode(graph: ModuleGraph, file: string): Promise<ModuleNode> {
  const node: ModuleNode = { entries: {}, named: [], namespaces: [], own: new Map(), stars: [] };
  const owned = graph.modules.has(file);
  if (!owned && inside(file, graph.convexDir)) return node;
  const source = await readProjectSource(file, graph.sources);
  node.entries = owned
    ? readCanonicalRegistrations(fileModuleId(graph.convexDir, file), file, source)
    : readCanonicalEntries(source);
  const reexports = readModuleReexports(source);
  const reexported = new Set(
    reexports.flatMap((reexport) =>
      reexport.kind === "named" ? reexport.names.map(([, exported]) => exported) : [],
    ),
  );
  for (const [name] of readLocalExportNames(source)) {
    if (reexported.has(name)) continue;
    node.own.set(name, { provenance: new Set([`${file}\0${name}`]) });
  }
  for (const [name, entry] of Object.entries(node.entries)) {
    node.own.set(name, { entry, provenance: new Set([`${file}\0${name}`]) });
  }
  for (const reexport of reexports) {
    if (reexport.kind === "namespace") {
      node.namespaces.push({ name: reexport.name, provenance: `${file}\0${reexport.name}` });
      continue;
    }
    const target = await resolveReexportTarget(graph, file, reexport.specifier);
    if (reexport.kind === "star") node.stars.push({ target });
    else node.named.push({ names: reexport.names, target });
  }
  return node;
}

async function ensureModuleNodes(graph: ModuleGraph, entry: string): Promise<void> {
  const pending = [entry];
  for (let file = pending.pop(); file !== undefined; file = pending.pop()) {
    if (graph.nodes.has(file)) continue;
    const node = await readModuleNode(graph, file);
    graph.nodes.set(file, node);
    graph.states.set(file, { explicit: cloneModuleNames(node.own), star: new Map() });
    graph.settled = false;
    for (const edge of [...node.named, ...node.stars]) {
      if (edge.target !== undefined) pending.push(edge.target);
    }
  }
}

function cloneModuleNames(
  names: ReadonlyMap<string, ModuleNameBinding>,
): Map<string, ModuleNameBinding> {
  return new Map(
    [...names].map(([name, binding]) => [
      name,
      { entry: binding.entry, provenance: new Set(binding.provenance) },
    ]),
  );
}

function mergeModuleName(
  map: Map<string, ModuleNameBinding>,
  name: string,
  binding: ModuleNameBinding,
): void {
  const existing = map.get(name);
  if (existing === undefined) {
    map.set(name, { entry: binding.entry, provenance: new Set(binding.provenance) });
    return;
  }
  existing.entry ??= binding.entry;
  for (const provenance of binding.provenance) existing.provenance.add(provenance);
}

function viewModuleNames(state: ModuleNameMaps | undefined): Map<string, ModuleNameBinding> {
  if (state === undefined) return new Map();
  const view = new Map(state.star);
  for (const [name, binding] of state.explicit) view.set(name, binding);
  return view;
}

function recomputeModuleNames(graph: ModuleGraph, node: ModuleNode): ModuleNameMaps {
  const explicit = cloneModuleNames(node.own);
  for (const edge of node.named) {
    const view = viewModuleNames(
      edge.target === undefined ? undefined : graph.states.get(edge.target),
    );
    for (const [sourceName, exported] of edge.names) {
      if (node.own.has(exported)) continue;
      const binding = view.get(sourceName);
      if (binding !== undefined) mergeModuleName(explicit, exported, binding);
    }
  }
  for (const namespace of node.namespaces) {
    mergeModuleName(explicit, namespace.name, { provenance: new Set([namespace.provenance]) });
  }
  const star = new Map<string, ModuleNameBinding>();
  for (const edge of node.stars) {
    const view = viewModuleNames(
      edge.target === undefined ? undefined : graph.states.get(edge.target),
    );
    for (const [name, binding] of view) {
      if (explicit.has(name)) continue;
      mergeModuleName(star, name, binding);
    }
  }
  return { explicit, star };
}

function joinModuleNames(
  previous: Map<string, ModuleNameBinding>,
  next: Map<string, ModuleNameBinding>,
): boolean {
  for (const [name, binding] of previous) mergeModuleName(next, name, binding);
  if (next.size > previous.size) return true;
  for (const [name, binding] of next) {
    const before = previous.get(name);
    if (before === undefined) return true;
    if (binding.provenance.size > before.provenance.size) return true;
    if (before.entry === undefined && binding.entry !== undefined) return true;
  }
  return false;
}

function resolveModuleNames(graph: ModuleGraph): void {
  const predecessors = new Map<string, Set<string>>();
  for (const [file, node] of graph.nodes) {
    for (const edge of [...node.named, ...node.stars]) {
      if (edge.target === undefined) continue;
      const known = predecessors.get(edge.target);
      if (known === undefined) predecessors.set(edge.target, new Set([file]));
      else known.add(file);
    }
  }
  const worklist = [...graph.nodes.keys()];
  const queued = new Set(worklist);
  let budget = (graph.nodes.size + 1) * graph.nodes.size;
  for (let file = worklist.shift(); file !== undefined; file = worklist.shift()) {
    if (budget <= 0) {
      throw new Error(
        `Convex module re-export resolution did not settle for ${[...queued].sort().join(", ")}`,
      );
    }
    budget -= 1;
    queued.delete(file);
    const previous = graph.states.get(file);
    const node = graph.nodes.get(file);
    if (previous === undefined || node === undefined) continue;
    const next = recomputeModuleNames(graph, node);
    const grewExplicit = joinModuleNames(previous.explicit, next.explicit);
    const grewStar = joinModuleNames(previous.star, next.star);
    if (!grewExplicit && !grewStar) continue;
    graph.states.set(file, next);
    for (const predecessor of predecessors.get(file) ?? []) {
      if (queued.has(predecessor)) continue;
      queued.add(predecessor);
      worklist.push(predecessor);
    }
  }
}

interface ModuleRegistrations {
  origins: Map<string, string>;
  registrations: Record<string, EmbeddedFunctionManifestEntry>;
}

async function readModuleRegistrations(
  graph: ModuleGraph,
  file: string,
): Promise<ModuleRegistrations> {
  await ensureModuleNodes(graph, file);
  if (!graph.settled) {
    resolveModuleNames(graph);
    graph.settled = true;
  }
  const node = graph.nodes.get(file);
  if (node === undefined) throw new Error(`Convex module ${file} was never read`);
  const view = viewModuleNames(graph.states.get(file));
  const moduleId = fileModuleId(graph.convexDir, file);
  const bindings = [...view.entries()].sort(([left], [right]) => (left < right ? -1 : 1));
  for (const [name, binding] of bindings) {
    if (binding.provenance.size < 2) continue;
    const files = [...new Set([...binding.provenance].map(definitionFile))].sort();
    throw new Error(
      `Convex module ${moduleId} re-exports ${name} from more than one definition: ${files.join(
        ", ",
      )}; re-export the one it should name explicitly`,
    );
  }
  const registrations: Record<string, EmbeddedFunctionManifestEntry> = { ...node.entries };
  const origins = new Map(Object.keys(node.entries).map((name) => [name, file]));
  for (const [name, binding] of bindings) {
    if (Object.hasOwn(registrations, name)) continue;
    const [first] = binding.provenance;
    if (binding.entry === undefined || first === undefined) continue;
    registrations[name] = binding.entry;
    origins.set(name, definitionFile(first));
  }
  return { origins, registrations };
}

/** The file half of a `${file}\0${ownName}` provenance entry. */
const definitionFile = (provenance: string): string =>
  provenance.slice(0, provenance.indexOf("\0"));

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

async function createProjectResolver(root: string): Promise<ProjectResolver> {
  const configPath = path.join(root, "tsconfig.json");
  let compilerOptions: Record<string, unknown>;
  try {
    const config = record(JSON.parse(stripJsonComments(await readFile(configPath, "utf8"))));
    compilerOptions = record(config?.compilerOptions) ?? {};
  } catch {
    return { paths: [], resolved: new Map() };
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
  return { baseUrl, paths, resolved: new Map() };
}

async function resolveProjectImport(
  importer: string,
  specifier: string,
  resolver: ProjectResolver,
): Promise<string | undefined> {
  if (specifier.startsWith("node:") || specifier.startsWith("data:")) return undefined;
  const bases: string[] = [];
  let matchedAlias = false;
  if (specifier.startsWith(".")) {
    bases.push(path.resolve(path.dirname(importer), specifier));
  } else if (path.isAbsolute(specifier)) {
    bases.push(path.resolve(specifier));
  } else {
    for (const alias of resolver.paths) {
      const wildcard = matchPathPattern(alias.pattern, specifier);
      if (wildcard === undefined) continue;
      matchedAlias = true;
      for (const target of alias.targets) bases.push(target.replaceAll("*", wildcard));
    }
    if (!matchedAlias && resolver.baseUrl !== undefined) {
      const baseUrlTarget = path.resolve(resolver.baseUrl, specifier);
      if (await resolveSourcePath(baseUrlTarget, resolver)) bases.push(baseUrlTarget);
    }
  }
  for (const base of bases) {
    const resolved = await resolveSourcePath(base, resolver);
    if (resolved !== undefined) return resolved;
  }
  if (matchedAlias || specifier.startsWith(".") || path.isAbsolute(specifier)) {
    throw new Error(
      `Could not resolve project import ${JSON.stringify(specifier)} from ${importer}`,
    );
  }
  return undefined;
}

function matchPathPattern(pattern: string, specifier: string): string | undefined {
  const wildcard = pattern.indexOf("*");
  if (wildcard === -1) return pattern === specifier ? "" : undefined;
  const prefix = pattern.slice(0, wildcard);
  const suffix = pattern.slice(wildcard + 1);
  if (!specifier.startsWith(prefix) || !specifier.endsWith(suffix)) return undefined;
  return specifier.slice(prefix.length, specifier.length - suffix.length);
}

async function resolveSourcePath(
  base: string,
  resolver: ProjectResolver,
): Promise<string | undefined> {
  const memoized = resolver.resolved.get(base);
  if (memoized !== undefined || resolver.resolved.has(base)) return memoized;
  const resolved = await readSourcePath(base);
  resolver.resolved.set(base, resolved);
  return resolved;
}

async function readSourcePath(base: string): Promise<string | undefined> {
  const candidates: string[] = [base];
  const extension = path.extname(base);
  if ([".js", ".jsx", ".mjs", ".cjs"].includes(extension)) {
    const stem = base.slice(0, -extension.length);
    for (const sourceExtension of [".ts", ".tsx", ".mts", ".cts"] as const) {
      candidates.push(`${stem}${sourceExtension}`);
    }
  } else if (!PROJECT_SOURCE_EXTENSIONS.some((known) => known === extension)) {
    for (const sourceExtension of PROJECT_SOURCE_EXTENSIONS) {
      candidates.push(`${base}${sourceExtension}`, path.join(base, `index${sourceExtension}`));
    }
  }
  for (const candidate of candidates) {
    try {
      if ((await stat(candidate)).isFile()) return path.resolve(candidate);
    } catch {}
  }
  return undefined;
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
