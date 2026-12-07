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
import { compare } from "../lib/compare";
import type { Named } from "../../../../docs/spec/mutations/scheduler.yaml";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { EmbeddedDefinitionError, EmbeddedInvariantError } from "../lib/error";
import { parse } from "cjs-module-lexer";
import { stat } from "node:fs/promises";
import path from "node:path";

import { Evaluator, type Registration } from "./evaluate";
import { Generated } from "./generated";
import { Packer, type Packed } from "./packer";
import { ModuleGraph, type FunctionPlacement } from "./graph";
import { Project } from "./project";
import { Resolver } from "./resolver";
import { Virtual } from "./virtual";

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

/** What scanning a project's sources found, before hashing. */
interface Scan {
  /** Namespaced device-only module IDs mapped to their source files. */
  localModules: Record<string, { file: string }>;
  manifest: EmbeddedFunctionManifest;
  /** Convex module IDs mapped to absolute source file paths. */
  modules: Record<string, string>;
  /** What each `"use node"` module exports, by its Convex module ID ({@link Named}). */
  node: Record<string, readonly string[]>;
}

const LOCAL_ENTRYPOINT = "@estifanos-sh/convex-embedded/local";

/**
 * The embedded bundle of one project: its schema and function modules, the device-only modules
 * beside them, and the module graph hash every runtime adapter stamps.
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
  /**
   * The file of each device-only module, under every path an import may name it by: the file
   * itself, the file without its extension, and an index file's directory.
   */
  readonly localImports: ReadonlyMap<string, string>;
  /** Named exports that the generated immutable facade replaces for each local module. */
  readonly localExports: Record<string, string[]>;
  /**
   * Hash of the manifest plus every device source under its logical module id, used by the
   * runtime identity: no checkout path, bundler root, timestamp, or package version enters it.
   */
  readonly moduleGraphHash: string;
  /**
   * The function references each device-capable module's import closure spells, by its Convex
   * module id (`ModuleGraph.reach`).
   */
  readonly reach: Record<string, ReadonlyArray<readonly string[]>>;
  /** The schema file plus every source a device entrypoint reaches, as a host watches them. */
  readonly files: ReadonlySet<string>;
  /** The checked-in generated files; `write()` writes them beside the schema. */
  readonly generated: Generated;
  /** The virtual modules a platform entry imports. */
  readonly virtual: Virtual;
  readonly #node: Scan["node"];
  #pack: Packed | undefined;

  constructor(
    readonly project: Project,
    readonly graph: ModuleGraph,
    scan: Scan,
  ) {
    this.modules = scan.modules;
    this.localModules = scan.localModules;
    this.manifest = scan.manifest;
    this.#node = scan.node;
    this.files = new Set([project.schemaPath, ...graph.files]);
    this.reach = Object.fromEntries(
      Object.entries(this.modules).map(([moduleId, file]) => [
        moduleId,
        graph.reach.get(file) ?? [],
      ]),
    );
    const localImports = new Map<string, string>();
    for (const { file } of Object.values(this.localModules)) {
      const extension = path.extname(file);
      const names = [file];
      if (extension !== "") names.push(file.slice(0, -extension.length));
      if (path.basename(file, extension) === "index") names.push(path.dirname(file));
      for (const name of names) if (!localImports.has(name)) localImports.set(name, file);
    }
    this.localImports = localImports;
    this.localExports = {};
    for (const moduleId of Object.keys(this.localModules).sort()) {
      const module = this.localModules[moduleId];
      if (module === undefined) continue;
      const source = graph.source(module.file);
      this.localExports[moduleId] = [
        ...new Set(source.default ? [...source.exports, "default"] : source.exports),
      ];
    }
    // Convex writes `_generated/` from the modules this hashes, after the bundler writes its own
    // (the transports), so hashing it too would take a second pass to settle.
    const hashed = [...graph.files].filter((file) => !Project.codegen(file));
    const modules = hashed.sort().map((file) => {
      const localModuleId = this.local(file);
      // Relative to the functions directory, never the root: each host roots the same
      // application elsewhere (Vite its app, Metro the workspace) and must write the same file.
      const id =
        localModuleId ?? `app/${path.relative(project.convexDir, file).split(path.sep).join("/")}`;
      const exports = (
        localModuleId === undefined ? [] : (this.localExports[localModuleId] ?? [])
      ).map((name) => ({ name, reference: `${localModuleId}:${name}` }));
      return { contentHash: hashBytes(graph.source(file).source), exports, id };
    });
    this.moduleGraphHash = hashJson({ manifest: this.manifest, modules });
    this.generated = new Generated(project, this, new Set(Object.keys(scan.node)));
    this.virtual = new Virtual(this);
  }

  /**
   * Discovers the project's schema and function modules and evaluates their registrations.
   *
   * @throws `EMBEDDED_DEFINITION` if the schema or embedded entrypoint cannot be found, a module
   * fails to evaluate, two source files produce the same module ID, or a device module reaches a
   * remote or Node-only module.
   */
  static async open(project: Project): Promise<Bundle> {
    await exists(project.schemaPath, `Could not find Convex schema at ${project.schemaPath}`);
    await exists(
      project.embeddedPath,
      `Could not find Convex embedded entrypoint at ${project.embeddedPath}. Create convex/embedded.ts and export pull and push.`,
    );
    const resolver = new Resolver();
    const graph = new ModuleGraph(project, resolver);
    const convexFiles = await project.entries();
    await graph.read(project.schemaPath);
    const localModules = await localModulesUnder(project, graph);

    // Set iteration visits what the loop adds: the Convex sources the deployed modules reach.
    const deployed = new Set(convexFiles);
    for (const file of deployed) {
      for (const { specifier, type } of (await graph.read(file)).imports) {
        if (type) continue;
        if (specifier === LOCAL_ENTRYPOINT) {
          throw new EmbeddedDefinitionError(
            `Convex module ${file} must not import ${LOCAL_ENTRYPOINT}; device-only functions live under the bundler local directories`,
          );
        }
        if (project.generated(file, specifier) || project.builders(file, specifier) !== undefined)
          continue;
        let target: string | undefined;
        try {
          target = resolver.resolve(file, specifier);
        } catch {
          continue;
        }
        if (target === undefined) continue;
        if (project.localModuleId(path.normalize(target)) !== undefined) {
          throw new EmbeddedDefinitionError(
            `Convex module ${file} must not import device-only module ${target}; device-only code never deploys`,
          );
        }
        if (project.source(target)) deployed.add(target);
      }
    }

    const scanned = new Set<string>();
    const node: Scan["node"] = {};
    const seen = new Map<string, string>();
    for (const file of convexFiles) {
      if (file === project.generatedPath) continue;
      if (file === project.schemaPath || file === project.embeddedPath) continue;
      if (project.generates(file)) continue;
      const moduleId = Project.moduleId(project.convexDir, file);
      const existing = seen.get(moduleId);
      if (existing !== undefined) {
        throw new EmbeddedDefinitionError(
          `Duplicate Convex module id "${moduleId}" from "${existing}" and "${file}".`,
        );
      }
      seen.set(moduleId, file);
      if (graph.source(file).node) {
        graph.place(file, "node");
        node[moduleId] = await exported(resolver, graph, file);
      } else scanned.add(file);
    }
    const evaluated = await Evaluator.open(project, resolver, [...scanned]);
    for (const [file, failure] of evaluated.failures) {
      throw new EmbeddedDefinitionError(
        `Convex module ${Project.moduleId(project.convexDir, file)} in ${file} failed to evaluate:\n${failure}`,
      );
    }
    const modules: Record<string, string> = {};
    const manifest: EmbeddedFunctionManifest = {};
    for (const file of scanned) {
      const moduleId = Project.moduleId(project.convexDir, file);
      const module = evaluated.modules.get(file);
      if (module === undefined)
        throw new EmbeddedInvariantError(`Convex module ${file} was never evaluated`);
      const registrations = module.registrations;
      if (Object.keys(registrations).length === 0) continue;
      if (moduleId === "local" || moduleId.startsWith("local/")) {
        throw new EmbeddedDefinitionError(
          `Convex module ${moduleId} uses the reserved local/ function namespace; move it outside convex/local`,
        );
      }
      const placement = uniformPlacement(registrations);
      if (placement === undefined) {
        const mixed = Object.entries(registrations)
          .sort(([left], [right]) => compare(left, right))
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
      if (graph.placement(file) !== undefined || scanned.has(file)) continue;
      const placement = uniformPlacement(module.registrations);
      if (placement !== undefined) graph.place(file, placement);
    }

    const entrypoints = [
      ...Object.values(modules),
      ...Object.values(localModules).map((module) => module.file),
    ];
    for (const file of entrypoints) await graph.visit(file);

    return new Bundle(project, graph, { localModules, manifest, modules, node });
  }

  /** The device pack: the bundle's functions as the QuickJS bytecode the core runs. */
  get pack(): Packed | undefined {
    return this.#pack;
  }

  /**
   * Compiles the device pack into `dir`, by default beside the generated contract, which the
   * registry carries, its manifest signed with `signingKey` when one is given.
   */
  async compile(signingKey?: string, dir: string = this.generated.pack): Promise<this> {
    this.#pack ??= await Packer.pack(this, this.#node, dir, signingKey);
    return this;
  }

  /** The id of the discovered device-only module at `file`, or `undefined` for any other file. */
  local(file: string): string | undefined {
    const checked = path.normalize(file);
    const moduleId = this.project.localModuleId(checked);
    return moduleId !== undefined && this.localModules[moduleId]?.file === checked
      ? moduleId
      : undefined;
  }
}

/**
 * What a `"use node"` module exports, read unevaluated: its top level may need its deployment.
 * An `export *` is followed into packages too, which Convex bundles into the module, and a
 * CommonJS package's names are the ones Node's own interop reads (`cjs-module-lexer`).
 */
async function exported(resolver: Resolver, graph: ModuleGraph, file: string): Promise<string[]> {
  const source = graph.source(file);
  const names = new Set(source.default ? [...source.exports, "default"] : source.exports);
  const reached = new Set([file]);
  for (const at of reached) {
    const read = await graph.read(at);
    const cjs = at !== file && !read.esm ? parse(read.source) : undefined;
    const exports = cjs?.exports ?? read.exports;
    const specifiers = cjs?.reexports ?? read.stars;
    if (at !== file) for (const name of exports) if (name !== "default") names.add(name);
    for (const specifier of specifiers) {
      const target = resolver.file(at, specifier);
      if (target !== undefined) reached.add(target);
    }
  }
  return [...names].sort();
}

async function exists(file: string, message: string): Promise<void> {
  try {
    if ((await stat(file)).isFile()) return;
  } catch {}
  throw new EmbeddedDefinitionError(message);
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

function hashBytes(bytes: string | Uint8Array): string {
  const hasher = new Hasher(Domain.ASSET);
  return Hex.encode(
    (typeof bytes === "string" ? hasher.text(bytes) : hasher.bytes(bytes)).finish(),
  );
}

function hashJson(value: unknown): string {
  return hashBytes(JSON.stringify(value));
}
