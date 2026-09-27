/**
 * Discovery of the Convex files an embedded application bundles.
 *
 * @remarks
 * Framework adapters open a bundle to render the virtual module consumed by the browser
 * runtime. Application code usually uses `@estifanos-sh/convex-embedded/vite` or
 * `@estifanos-sh/convex-embedded/unplugin` instead.
 *
 * @packageDocumentation
 */
import { EmbeddedDefinitionError, EmbeddedInvariantError } from "../lib/error";
import { createHash } from "node:crypto";
import { stat } from "node:fs/promises";
import path from "node:path";

import { CURRENT_MOBILE_BRIDGE_CONTRACT_ID } from "../expo/contract";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";
import { Evaluator, sourcePath, type EvaluatedModule, type Registration } from "./evaluate";
import { Generated } from "./generated";
import { ModuleGraph, type FunctionPlacement } from "./graph";
import { Project } from "./project";
import { Resolver } from "./resolver";
import { Virtual } from "./virtual";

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

/** What scanning a project's sources found, before hashing. */
interface Scan {
  /** Convex modules that contributed nothing to the manifest, sorted by module id. */
  diagnostics: EmbeddedModuleDiagnostic[];
  /** Namespaced device-only module IDs mapped to their source files. */
  localModules: Record<string, { file: string }>;
  manifest: EmbeddedFunctionManifest;
  /** Convex module IDs mapped to absolute source file paths. */
  modules: Record<string, string>;
}

const LOCAL_ENTRYPOINT = "@estifanos-sh/convex-embedded/local";
const SYSTEM_MODULE_RE =
  /^(?:convex\.config|auth\.config|crons|http)\.(?:ts|tsx|mts|cts|js|jsx|mjs|cjs)$/;
const GENERATED_MODULE_RE = /^embedded\.generated\.(?:ts|tsx|mts|cts|js|jsx|mjs|cjs)$/;

/**
 * The embedded bundle of one project: its schema and function modules, the device-only modules
 * beside them, and the content-addressed artifact every runtime adapter consumes.
 *
 * @remarks
 * `modules` excludes the schema file and generated Convex files.
 *
 * @example
 * ```ts
 * const bundle = await Bundle.open(new Project({ analysis, root: process.cwd() }));
 * await bundle.generated.write();
 * ```
 *
 * @public
 */
export class Bundle {
  /** Convex module IDs mapped to absolute source file paths. */
  readonly modules: Record<string, string>;
  /** Namespaced device-only module IDs mapped to their source files. */
  readonly localModules: Record<string, { file: string }>;
  /** Canonical function registrations included in the device artifact. */
  readonly manifest: EmbeddedFunctionManifest;
  /** Convex modules that contributed nothing to the manifest, sorted by module id. */
  readonly diagnostics: EmbeddedModuleDiagnostic[];
  /** Named exports that the generated immutable facade replaces for each local module. */
  readonly localExports: Record<string, string[]>;
  /** Hash of the current schema source bytes. */
  readonly schemaSourceHash: string;
  /** Hash of the canonical function manifest. */
  readonly manifestHash: string;
  /** Hash of the manifest plus every device source, used by the runtime identity. */
  readonly moduleGraphHash: string;
  /**
   * Deterministic application artifact consumed by every runtime adapter.
   *
   * This is deliberately separate from the generated Convex contract: it describes executable
   * application code, not the package's durable store contract.
   */
  readonly artifact: AppArtifact;
  /** The schema file plus every source a device entrypoint reaches, as a host watches them. */
  readonly files: ReadonlySet<string>;
  readonly generated: Generated;
  readonly virtual: Virtual;

  constructor(
    readonly project: Project,
    readonly graph: ModuleGraph,
    scan: Scan,
  ) {
    this.modules = scan.modules;
    this.localModules = scan.localModules;
    this.manifest = scan.manifest;
    this.diagnostics = scan.diagnostics;
    this.schemaSourceHash = hashBytes(graph.source(project.schemaPath).source);
    this.manifestHash = hashJson(this.manifest);
    this.files = new Set([project.schemaPath, ...graph.files]);
    this.localExports = {};
    for (const moduleId of Object.keys(this.localModules).sort()) {
      const module = this.localModules[moduleId];
      if (module === undefined) continue;
      this.localExports[moduleId] = graph.source(module.file).exports.map(([name]) => name);
    }
    const artifactModules = [...graph.files].sort().map((file) => {
      const localModuleId = this.local(file);
      const id = localModuleId ?? `app/${project.relative(file)}`;
      const exports = (
        localModuleId === undefined ? [] : (this.localExports[localModuleId] ?? [])
      ).map((name) => ({ name, reference: `${localModuleId}:${name}` }));
      return { contentHash: hashBytes(graph.source(file).source), exports, id };
    });
    const executionHash = hashJson({ manifest: this.manifest, modules: artifactModules });
    const schemaHash = project.schema.runtimeStoreSchema.hash;
    if (schemaHash === undefined) {
      throw new EmbeddedDefinitionError(
        "Embedded application artifact requires a generated runtime schema hash",
      );
    }
    const setups = [...this.setups()]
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
    const artifact = {
      executionHash,
      expectedBinding: {
        mobileContractId: CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
        storageContractId: CURRENT_STORAGE_BINDING_CONTRACT_ID,
      },
      modules: artifactModules,
      replicationHash: this.manifestHash,
      schemaHash,
      setups,
    };
    this.artifact = { ...artifact, artifactHash: hashJson(artifact) };
    this.moduleGraphHash = executionHash;
    this.generated = new Generated(project, this.manifest, {
      manifestHash: this.manifestHash,
      schemaSourceHash: this.schemaSourceHash,
    });
    this.virtual = new Virtual(this);
  }

  /**
   * Discovers the project's schema and function modules and evaluates their registrations.
   *
   * @throws If the schema or embedded entrypoint cannot be found, a module fails to evaluate,
   * two source files produce the same module ID, or a device module reaches a remote or
   * Node-only module.
   */
  static async open(project: Project): Promise<Bundle> {
    await exists(project.schemaPath, `Could not find Convex schema at ${project.schemaPath}`);
    await exists(
      project.embeddedPath,
      `Could not find Convex embedded entrypoint at ${project.embeddedPath}. Create convex/embedded.ts and export pull and push.`,
    );
    const resolver = await Resolver.open(project.root);
    const graph = new ModuleGraph(project, resolver);
    const convexFiles = await project.list(project.convexDir);
    for (const file of convexFiles) await graph.read(file);
    await graph.read(project.schemaPath);
    const localModules = await localModulesUnder(project, graph);

    for (const file of convexFiles) {
      for (const { specifier, type } of graph.source(file).imports) {
        if (type) continue;
        if (specifier === LOCAL_ENTRYPOINT) {
          throw new EmbeddedDefinitionError(
            `Convex module ${file} must not import ${LOCAL_ENTRYPOINT}; device-only functions live under the bundler local directories`,
          );
        }
        if (project.localDirs.length === 0) continue;
        let target: string | undefined;
        try {
          target = resolver.resolve(file, specifier);
        } catch {
          continue;
        }
        if (target !== undefined && project.localModuleId(path.normalize(target)) !== undefined) {
          throw new EmbeddedDefinitionError(
            `Convex module ${file} must not import device-only module ${target}; device-only code never deploys`,
          );
        }
      }
    }

    const scanned: string[] = [];
    const seen = new Map<string, string>();
    for (const file of convexFiles) {
      const name = path.basename(file);
      if (file === project.generatedPath || SYSTEM_MODULE_RE.test(name)) continue;
      if (GENERATED_MODULE_RE.test(name)) continue;
      if (file === project.schemaPath || file === project.embeddedPath) continue;
      if (graph.source(file).node) {
        graph.place(file, "node");
        continue;
      }
      const moduleId = Project.moduleId(project.convexDir, file);
      const existing = seen.get(moduleId);
      if (existing !== undefined) {
        throw new EmbeddedDefinitionError(
          `Duplicate Convex module id "${moduleId}" from "${existing}" and "${file}".`,
        );
      }
      seen.set(moduleId, file);
      scanned.push(file);
    }
    const evaluated = await Evaluator.open(project, resolver, scanned);
    for (const [file, failure] of evaluated.failures) {
      throw new EmbeddedDefinitionError(
        `Convex module ${Project.moduleId(project.convexDir, file)} in ${file} failed to evaluate:\n${failure}`,
      );
    }
    const modules: Record<string, string> = {};
    const manifest: EmbeddedFunctionManifest = {};
    const silent: Array<{ file: string; moduleId: string }> = [];
    for (const file of scanned) {
      const moduleId = Project.moduleId(project.convexDir, file);
      const module = evaluated.modules.get(file);
      if (module === undefined)
        throw new EmbeddedInvariantError(`Convex module ${file} was never evaluated`);
      const registrations = moduleRegistrations(moduleId, file, module);
      if (Object.keys(registrations).length === 0) {
        silent.push({ file, moduleId });
        continue;
      }
      if (moduleId === "local" || moduleId.startsWith("local/")) {
        throw new EmbeddedDefinitionError(
          `Convex module ${moduleId} uses the reserved local/ function namespace; move it outside convex/local`,
        );
      }
      if ((path.basename(file).match(/\./g) ?? []).length > 1) {
        throw new EmbeddedDefinitionError(
          `Convex module ${moduleId} in ${file} contains multiple dots, which the Convex CLI silently skips; rename the module`,
        );
      }
      const placement = uniformPlacement(registrations);
      if (placement === undefined) {
        const mixed = Object.entries(registrations)
          .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
          .map(([name, entry]) => `${name} is ${entry.placement}`);
        throw new EmbeddedDefinitionError(
          `Convex module ${moduleId} in ${file} mixes embedded function placements: ${mixed.join(", ")}`,
        );
      }
      graph.place(file, placement);
      manifest[moduleId] = registrations;
      if (placement !== "remote") modules[moduleId] = file;
    }
    for (const [file, module] of evaluated.modules) {
      if (graph.placement(file) !== undefined || scanned.includes(file)) continue;
      const placement = uniformPlacement(module.registrations);
      if (placement !== undefined) graph.place(file, placement);
    }

    const entrypoints = [
      ...Object.values(modules),
      ...Object.values(localModules).map((module) => module.file),
    ];
    for (const file of entrypoints) await graph.visit(file);

    const diagnostics: EmbeddedModuleDiagnostic[] = silent
      .filter((module) => !graph.files.has(module.file))
      .map((module): EmbeddedModuleDiagnostic => ({
        code: "no-registrations",
        exports: [...(evaluated.modules.get(module.file)?.exports ?? [])].sort(),
        file: module.file,
        moduleId: module.moduleId,
      }))
      .sort((left, right) =>
        left.moduleId < right.moduleId ? -1 : left.moduleId > right.moduleId ? 1 : 0,
      );
    return new Bundle(project, graph, { diagnostics, localModules, manifest, modules });
  }

  /** The id of the discovered device-only module at `file`, or `undefined` for any other file. */
  local(file: string): string | undefined {
    const checked = path.normalize(file);
    const moduleId = this.project.localModuleId(checked);
    return moduleId !== undefined && this.localModules[moduleId]?.file === checked
      ? moduleId
      : undefined;
  }

  /** The warning each diagnostic reads as. */
  warnings(): string[] {
    return this.diagnostics.map(
      (diagnostic) =>
        `convex-embedded: ${diagnostic.moduleId} (${diagnostic.file}) exports ${diagnostic.exports.join(
          ", ",
        )} but registers no embedded function; the device manifest has no entry for it.`,
    );
  }

  /**
   * The setup exports of every local module: its own, and the ones it re-exports by name from
   * another local module, followed to a fixed point so a cycle of re-exports resolves like ESM.
   */
  private setups(): Map<string, Set<string>> {
    const moduleByFile = new Map(
      Object.entries(this.localModules).map(([moduleId, module]) => [
        path.normalize(module.file),
        moduleId,
      ]),
    );
    const files = new Map(
      Object.entries(this.localModules)
        .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
        .map(([moduleId, module]) => [moduleId, path.normalize(module.file)]),
    );
    const setups = new Map(
      [...files].map(([moduleId, file]) => [moduleId, new Set(this.graph.source(file).setups)]),
    );
    for (let grew = true; grew;) {
      grew = false;
      for (const [moduleId, file] of files) {
        const exported = setups.get(moduleId);
        for (const reexport of this.graph.source(file).reexports) {
          const target = localReexport(file, reexport.specifier, moduleByFile);
          const targetExports = target === undefined ? undefined : setups.get(target);
          if (exported === undefined || targetExports === undefined) continue;
          for (const [sourceName, exportedName] of reexport.names) {
            if (targetExports.has(sourceName) && !exported.has(exportedName)) {
              exported.add(exportedName);
              grew = true;
            }
          }
        }
      }
    }
    return setups;
  }
}

async function exists(file: string, message: string): Promise<void> {
  try {
    if ((await stat(file)).isFile()) return;
  } catch {}
  throw new EmbeddedDefinitionError(message);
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
    throw new EmbeddedDefinitionError(
      `Convex module ${moduleId} in ${file} registers ${registered.join(", ")} through replicated or remote but ${module.plain.join(", ")} through neither; register every function of a module through the embedded builders`,
    );
  }
  return module.registrations;
}

/** The one placement every registration shares, or `undefined` when they differ or are none. */
function uniformPlacement(
  registrations: Record<string, Registration>,
): FunctionPlacement | undefined {
  const placements = new Set(Object.values(registrations).map((entry) => entry.placement));
  const [placement] = placements;
  return placements.size === 1 ? placement : undefined;
}

async function localModulesUnder(
  project: Project,
  graph: ModuleGraph,
): Promise<Scan["localModules"]> {
  const localModules: Scan["localModules"] = {};
  for (const localDir of project.localDirs) {
    for (const file of await project.list(localDir)) {
      const source = await graph.read(file);
      graph.place(file, "local");
      const moduleId = `local/${Project.moduleId(localDir, file)}`;
      if (source.star) {
        throw new EmbeddedDefinitionError(
          `device-only module ${moduleId} uses export *; generated local facades require named re-exports so setup references remain immutable`,
        );
      }
      const existing = localModules[moduleId];
      if (existing !== undefined) {
        throw new EmbeddedDefinitionError(
          `Duplicate local module id "${moduleId}" from "${existing.file}" and "${file}".`,
        );
      }
      localModules[moduleId] = { file };
    }
  }
  return localModules;
}

function localReexport(
  importer: string,
  specifier: string,
  moduleByFile: ReadonlyMap<string, string>,
): string | undefined {
  if (!specifier.startsWith(".") && !path.isAbsolute(specifier)) return undefined;
  const file = sourcePath(path.resolve(path.dirname(importer), specifier));
  return file === undefined ? undefined : moduleByFile.get(path.normalize(file));
}

function hashBytes(bytes: string | Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex").slice(0, 16);
}

function hashJson(value: unknown): string {
  return hashBytes(JSON.stringify(value));
}
