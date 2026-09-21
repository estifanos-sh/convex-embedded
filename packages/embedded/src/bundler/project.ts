import type { Dirent } from "node:fs";
import { readdir } from "node:fs/promises";
import path from "node:path";

import { withEmbeddedComponentTables, type EmbeddedSchemaAnalysis } from "../schema/define";
import type { StoreSchema } from "../storage/types";

/**
 * Where an application keeps its Convex sources, device-only modules, and generated contract.
 *
 * @example
 * ```ts
 * const bundle = await Bundle.open(
 *   new Project({ analysis: analyzeEmbeddedSchema(schema), root: process.cwd() }),
 * );
 * ```
 *
 * @public
 */
export interface ProjectInput {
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

/** Schema analysis serialized into the generated embedded application contract. */
export interface EmbeddedGeneratedSchema extends EmbeddedSchemaAnalysis {
  runtimeStoreSchema: StoreSchema;
}

const SOURCE_EXTENSIONS = /\.(?:ts|tsx|mts|cts|js|jsx|mjs|cjs)$/;
const DECLARATION_EXTENSIONS = /\.d\.(?:ts|mts|cts)$/;
const TS_EXTENSIONS = /\.(?:ts|tsx|mts|cts)$/;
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
];

/**
 * One application's layout: its resolved roots, the schema it compiles against, and how a
 * file under those roots is named.
 *
 * @public
 */
export class Project {
  readonly analysis: EmbeddedSchemaAnalysis;
  readonly root: string;
  readonly convexDir: string;
  readonly schemaPath: string;
  readonly embeddedPath: string;
  readonly generatedPath: string;
  readonly localDirs: readonly string[];
  /** Placement-aware device schema inlined into the virtual registry. */
  readonly schema: EmbeddedGeneratedSchema;

  constructor(input: ProjectInput) {
    this.analysis = input.analysis;
    this.root = path.resolve(input.root ?? process.cwd());
    this.convexDir = under(this.root, input.convexDir ?? "convex");
    this.schemaPath = under(this.convexDir, input.schemaPath ?? "schema.ts");
    this.embeddedPath = under(this.convexDir, "embedded.ts");
    this.generatedPath = under(this.convexDir, input.generatedPath ?? "embedded.generated.ts");
    const local = input.local === undefined ? [] : [input.local].flat();
    this.localDirs = local.map((dir) => under(this.root, dir));
    for (const [index, localDir] of this.localDirs.entries()) {
      if (inside(localDir, this.convexDir) || inside(this.convexDir, localDir)) {
        throw new Error(
          `local function directory ${localDir} must live outside the Convex directory ${this.convexDir}`,
        );
      }
      for (const other of this.localDirs.slice(index + 1)) {
        if (inside(localDir, other) || inside(other, localDir)) {
          throw new Error(`local function directories ${localDir} and ${other} must not overlap`);
        }
      }
    }
    this.schema = {
      ...input.analysis,
      runtimeStoreSchema: withEmbeddedComponentTables(input.analysis.storeSchema),
    };
  }

  /** The Convex module id of a file under `dir`: its path there without the extension. */
  static moduleId(dir: string, file: string): string {
    return posix(path.relative(dir, file)).replace(/\.[^.]+$/, "");
  }

  /** The device-only module id of a file under one of the local roots. */
  localModuleId(file: string): string | undefined {
    const dir = this.localDirs.find((localDir) => inside(file, localDir));
    return dir === undefined ? undefined : `local/${Project.moduleId(dir, file)}`;
  }

  /** Whether `file` is a TypeScript source under a Convex or local root outside `_generated`. */
  source(file: string): boolean {
    const resolved = path.resolve(file);
    const dir = [this.convexDir, ...this.localDirs].find((root) => inside(resolved, root));
    if (dir === undefined) return false;
    if (!TS_EXTENSIONS.test(resolved) || DECLARATION_EXTENSIONS.test(resolved)) return false;
    return path
      .relative(dir, resolved)
      .split(path.sep)
      .every((part) => part !== "_generated");
  }

  /** Whether a relative or absolute `specifier` from `importer` names the generated contract. */
  generated(importer: string, specifier: string): boolean {
    if (!specifier.startsWith(".") && !path.isAbsolute(specifier)) return false;
    const base = path.resolve(path.dirname(importer), specifier);
    if (base === this.generatedPath) return true;
    if (base.replace(/\.[^.]+$/, "") === this.generatedPath.replace(/\.[^.]+$/, "")) return true;
    return PROJECT_SOURCE_EXTENSIONS.some(
      (extension) => `${base}${extension}` === this.generatedPath,
    );
  }

  /** The path of `file` relative to the project root, in posix spelling. */
  relative(file: string): string {
    return posix(path.relative(this.root, file));
  }

  /** Every source file under `dir`, sorted; a missing directory lists nothing. */
  async list(dir: string): Promise<string[]> {
    let entries: Dirent[];
    try {
      entries = await readdir(dir, { withFileTypes: true });
    } catch {
      return [];
    }
    const files = await Promise.all(
      entries.map(async (entry): Promise<string[]> => {
        const next = path.join(dir, entry.name);
        if (entry.isDirectory()) return entry.name === "_generated" ? [] : this.list(next);
        const source =
          entry.isFile() &&
          SOURCE_EXTENSIONS.test(entry.name) &&
          !DECLARATION_EXTENSIONS.test(entry.name);
        return source ? [next] : [];
      }),
    );
    return files.flat().sort();
  }
}

function under(root: string, value: string): string {
  return path.resolve(path.isAbsolute(value) ? value : path.join(root, value));
}

function inside(file: string, dir: string): boolean {
  const relative = path.relative(dir, file);
  return relative === "" || (!relative.startsWith("..") && !path.isAbsolute(relative));
}

function posix(value: string): string {
  return value.split(path.sep).join("/");
}
