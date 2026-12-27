/** {@link Found} {@link Rendered} */
import { compare } from "../lib/compare";
import type { Named } from "../../../../docs/spec/mutations/scheduler.yaml";
import type {
  Compiled,
  Entries,
  Evaluated,
  Found,
  Hashed,
  Reached,
  Rendered,
  Sandboxed,
  Spelled,
  Watched,
  Written,
} from "../../../../docs/spec/runtime/bundler.yaml";
import type { Signed } from "../../../../docs/spec/runtime/pack/signature.yaml";
import type { Device } from "../../../../docs/spec/runtime/local.yaml";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { EmbeddedDefinitionError, EmbeddedInvariantError } from "../lib/error";
import { ensureFinite } from "../schema/meta";
import { parse } from "cjs-module-lexer";
import type { ValidatorJSON } from "convex/values";
import { rm, stat, writeFile } from "node:fs/promises";
import path from "node:path";

import { Evaluator, type Registration } from "./evaluate";
import { Generated } from "./generated";
import { Installed } from "./installed";
import { Packer, type Packed } from "./packer";
import { ModuleGraph, type FunctionPlacement } from "./graph";
import { Project } from "./project";
import { Resolver } from "./resolver";
import { Virtual } from "./virtual";

/** {@link Evaluated} */
export type EmbeddedFunctionKind = "query" | "mutation" | "action";
/** {@link Evaluated} */
export type EmbeddedFunctionVisibility = "public" | "internal";

/** {@link Evaluated} */
export type EmbeddedFunctionManifestEntry = Registration;

/** {@link Evaluated} */
export type EmbeddedFunctionManifest = Record<
  string,
  Record<string, EmbeddedFunctionManifestEntry>
>;

/** {@link Evaluated} */
interface Scan {
  /** {@link Reached} {@link Device} */
  localModules: Record<string, { file: string }>;
  manifest: EmbeddedFunctionManifest;
  /** {@link Entries} */
  modules: Record<string, string>;
  /** {@link Evaluated} {@link Named} */
  node: Record<string, readonly string[]>;
}

const LOCAL_ENTRYPOINT = "@estifanos-sh/convex-embedded/local";

/** {@link Reached} {@link Hashed} {@link Written} */
export class Bundle {
  /** {@link Entries} */
  readonly modules: Record<string, string>;
  /** {@link Reached} {@link Device} */
  readonly localModules: Record<string, { file: string }>;
  /** {@link Evaluated} */
  readonly manifest: EmbeddedFunctionManifest;
  /** {@link Reached} */
  readonly localImports: ReadonlyMap<string, string>;
  /** {@link Reached} */
  readonly localExports: Record<string, string[]>;
  /** {@link Hashed} */
  readonly moduleGraphHash: string;
  /** {@link Written} */
  readonly kept: ReadonlyMap<string, string>;
  /** {@link Spelled} */
  readonly reach: Record<string, ReadonlyArray<readonly string[]>>;
  /** {@link Watched} */
  readonly files: ReadonlySet<string>;
  /** {@link Written} */
  readonly generated: Generated;
  /** {@link Rendered} */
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
    this.kept = reusing(graph, this.modules, this.manifest, project.embeddedPath);
    // docs/spec/runtime/bundler.yaml, Hashed
    const hashed = [...graph.files].filter((file) => !Project.codegen(file));
    const modules = hashed.sort().map((file) => {
      const localModuleId = this.local(file);
      // docs/spec/runtime/bundler.yaml, Hashed; docs/spec/runtime/bundler.yaml, Entries
      const id =
        localModuleId ?? `app/${path.relative(project.convexDir, file).split(path.sep).join("/")}`;
      const exports = (
        localModuleId === undefined ? [] : (this.localExports[localModuleId] ?? [])
      ).map((name) => ({ name, reference: `${localModuleId}:${name}` }));
      const source = this.kept.get(file) ?? graph.source(file).source;
      return { contentHash: hashBytes(source), exports, id };
    });
    this.moduleGraphHash = hashJson({ manifest: this.manifest, modules });
    this.generated = new Generated(project, this, new Set(Object.keys(scan.node)));
    this.virtual = new Virtual(this);
  }

  /** {@link Evaluated} {@link Reached} {@link Entries} {@link Sandboxed} */
  static async open(project: Project): Promise<Bundle> {
    await exists(project.schemaPath, `Could not find Convex schema at ${project.schemaPath}`);
    await exists(
      project.embeddedPath,
      `Could not find Convex embedded entrypoint at ${project.embeddedPath}. Create convex/embedded.ts and export pull and push.`,
    );
    const resolver = new Resolver();
    await new Installed(resolver).refuse(path.join(project.convexDir, "convex.config.ts"));
    const graph = new ModuleGraph(project, resolver);
    const convexFiles = await project.entries();
    await graph.read(project.schemaPath);
    const localModules = await localModulesUnder(project, graph);

    // docs/spec/runtime/bundler.yaml, Reached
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
      for (const [name, exported] of module.validators) {
        // docs/spec/runtime/bundler.yaml, Finite
        const validator: ValidatorJSON | null = JSON.parse(exported);
        if (validator !== null) ensureFinite(validator, `${moduleId}:${name}`);
      }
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

    for (const [moduleId, file] of Object.entries(modules))
      await graph.visit(
        file,
        Object.entries(manifest[moduleId] ?? {}).flatMap(([name, registration]) =>
          registration.kind === "mutation" ? [] : [name],
        ),
      );
    for (const { file } of Object.values(localModules)) {
      const source = graph.source(file);
      await graph.visit(file, source.default ? [...source.exports, "default"] : source.exports);
    }

    return new Bundle(project, graph, { localModules, manifest, modules, node });
  }

  /** {@link Compiled} */
  get pack(): Packed | undefined {
    return this.#pack;
  }

  /** {@link Compiled} {@link Signed} */
  async compile(signingKey?: string, dir: string = this.generated.pack): Promise<this> {
    if (this.#pack === undefined) {
      this.#pack = await new Packer().pack(this, this.#node, dir, signingKey);
      const key = path.join(path.dirname(dir), `${path.basename(dir, ".pack")}.key`);
      if (this.#pack.key === undefined) await rm(key, { force: true });
      else await writeFile(key, this.#pack.key);
    }
    return this;
  }

  /** {@link Reached} */
  local(file: string): string | undefined {
    const checked = path.normalize(file);
    const moduleId = this.project.localModuleId(checked);
    return moduleId !== undefined && this.localModules[moduleId]?.file === checked
      ? moduleId
      : undefined;
  }
}

/** {@link Evaluated} */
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

/** {@link Written} */
function reusing(
  graph: ModuleGraph,
  modules: Readonly<Record<string, string>>,
  manifest: EmbeddedFunctionManifest,
  embedded: string,
): Map<string, string> {
  const replicated = Object.entries(modules).flatMap(([moduleId, file]) =>
    Object.values(manifest[moduleId] ?? {}).some(({ placement }) => placement === "replicated")
      ? [file]
      : [],
  );
  const kept = new Map<string, string>();
  if (replicated.length === 0) return kept;
  for (const file of [...replicated, embedded]) {
    const { source, exports } = graph.source(file);
    const reused = Generated.reusing(source, exports);
    if (reused !== undefined) kept.set(file, reused);
  }
  return kept;
}

/** {@link Evaluated} */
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
