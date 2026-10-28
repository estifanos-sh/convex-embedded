import { EmbeddedDefinitionError } from "../lib/error";
import { realpathSync, type Dirent } from "node:fs";
import { readFile, readdir, stat } from "node:fs/promises";
import path from "node:path";

import type { EmbeddedSchemaAnalysis } from "../schema/define";
import type { StoreSchema } from "../storage/types";
import { Transport } from "../server/transport";

/**
 * Where an application keeps its Convex sources, device-only modules, and generated contract.
 *
 * @example
 * ```ts
 * const bundle = await Bundle.open(
 *   new Project({ analysis: schema.analysis, root: process.cwd() }),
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
  /** The device store layout the runtime opens: the application's tables and the component's. */
  runtimeStoreSchema: StoreSchema;
}

/**
 * The directory of each module's generated builders. Convex deploys it as modules that register
 * no function: its CLI skips only `_generated` (and refuses `_deps`), and a deployment takes `_`
 * in a module path.
 */
const BUILDERS = "_embedded";
const SOURCE_EXTENSIONS = /\.(?:ts|tsx|mts|cts|js|jsx|mjs|cjs)$/;
const DECLARATION_EXTENSIONS = /\.d\.(?:ts|mts|cts)$/;
const TS_EXTENSIONS = /\.(?:ts|tsx|mts|cts)$/;
const ENTRY_EXTENSIONS = [".js", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts", ".jsx"];
const MODULE_SYNTAX = /^\s{0,100}(?:import|export)/m;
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
  /** The generated Convex modules holding each replicated function's transport (`Transport`). */
  readonly transportDir: string;
  /** The generated modules holding each replicated module's builders (`Module`). */
  readonly buildersDir: string;
  readonly localDirs: readonly string[];

  constructor(input: ProjectInput) {
    this.analysis = input.analysis;
    this.root = real(path.resolve(input.root ?? process.cwd()));
    this.convexDir = under(this.root, input.convexDir ?? "convex");
    this.schemaPath = under(this.convexDir, input.schemaPath ?? "schema.ts");
    this.embeddedPath = under(this.convexDir, "embedded.ts");
    this.generatedPath = under(this.convexDir, input.generatedPath ?? "embedded.generated.ts");
    this.transportDir = under(this.convexDir, Transport.MODULE);
    this.buildersDir = under(this.convexDir, BUILDERS);
    if (path.relative(this.convexDir, this.generatedPath).split(path.sep).includes("_generated")) {
      throw new EmbeddedDefinitionError(
        `generatedPath ${this.generatedPath} must live outside Convex's _generated directory, which Convex's code generator empties of files it did not write; place it beside the schema, as the default embedded.generated.ts does`,
      );
    }
    const local = input.local === undefined ? [] : [input.local].flat();
    this.localDirs = local.map((dir) => under(this.root, dir));
    for (const [index, localDir] of this.localDirs.entries()) {
      if (inside(localDir, this.convexDir) || inside(this.convexDir, localDir)) {
        throw new EmbeddedDefinitionError(
          `local function directory ${localDir} must live outside the Convex directory ${this.convexDir}`,
        );
      }
      for (const other of this.localDirs.slice(index + 1)) {
        if (inside(localDir, other) || inside(other, localDir)) {
          throw new EmbeddedDefinitionError(
            `local function directories ${localDir} and ${other} must not overlap`,
          );
        }
      }
    }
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

  /**
   * Whether `file` is one Convex's code generator writes (a `_generated/` directory, this
   * application's or another it imports), from the modules beside it and Convex's own version.
   */
  static codegen(this: void, file: string): boolean {
    return path.resolve(file).split(path.sep).includes("_generated");
  }

  /** The Convex module id of `file`, or `undefined` for a file outside the Convex directory. */
  convexModuleId(file: string): string | undefined {
    return inside(file, this.convexDir) ? Project.moduleId(this.convexDir, file) : undefined;
  }

  /** The generated builders of the replicated module `moduleId`. */
  buildersPath(moduleId: string): string {
    return path.join(this.buildersDir, `${moduleId}.ts`);
  }

  /** The module whose generated builders `specifier` names from `importer`, if it names any. */
  builders(importer: string, specifier: string): string | undefined {
    if (!specifier.startsWith(".") && !path.isAbsolute(specifier)) return undefined;
    const base = path.resolve(path.dirname(importer), specifier).replace(/\.[cm]?[jt]sx?$/, "");
    if (!inside(base, this.buildersDir) || base === this.buildersDir) return undefined;
    if (inside(base, this.transportDir)) return undefined;
    return posix(path.relative(this.buildersDir, base));
  }

  /**
   * Whether `file` is a generated transport or builders module, which the bundler writes and
   * never scans.
   */
  generates(file: string): boolean {
    const resolved = path.resolve(file);
    return inside(resolved, this.transportDir) || inside(resolved, this.buildersDir);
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

  /**
   * The Convex directory's function modules, sorted: exactly the files the Convex CLI's
   * `entryPoints` (`convex/src/bundler/index.ts`) deploys. It skips a nested component's
   * directory, top-level `_generated/`, dotfiles, `#` files, `schema.ts`, a name with more than
   * one dot (`*.test.ts`, `*.d.ts`, `auth.config.ts`), a path with a space, and a TypeScript file
   * with no `import` or `export`; a file under `_deps/` is refused as Convex refuses it.
   */
  async entries(): Promise<string[]> {
    const files = await walk(this.convexDir);
    const entries = await Promise.all(
      files.map(async (file): Promise<string[]> => {
        const relative = path.relative(this.convexDir, file);
        const base = path.basename(file);
        if (relative.startsWith(`_deps${path.sep}`)) {
          throw new EmbeddedDefinitionError(
            `The path "${file}" is within the "_deps" directory, which Convex reserves for dependencies.`,
          );
        }
        const skipped =
          !ENTRY_EXTENSIONS.some((extension) => relative.endsWith(extension)) ||
          relative.startsWith(`_generated${path.sep}`) ||
          base.startsWith(".") ||
          base.startsWith("#") ||
          base === "schema.ts" ||
          base === "schema.js" ||
          (base.match(/\./g) ?? []).length > 1 ||
          relative.includes(" ");
        if (skipped) return [];
        if (!file.endsWith(".ts") && !file.endsWith(".tsx")) return [file];
        return MODULE_SYNTAX.test(await readFile(file, "utf8")) ? [file] : [];
      }),
    );
    return entries.flat().sort();
  }
}

/** Every file under `dir`, skipping a directory that defines a nested component. */
async function walk(dir: string): Promise<string[]> {
  const entries = await readdir(dir, { withFileTypes: true });
  const files = await Promise.all(
    entries.map(async (entry): Promise<string[]> => {
      const next = path.join(dir, entry.name);
      if (entry.isFile()) return [next];
      if (!entry.isDirectory()) return [];
      return (await present(path.join(next, "convex.config.ts"))) ? [] : walk(next);
    }),
  );
  return files.flat();
}

async function present(file: string): Promise<boolean> {
  try {
    await stat(file);
    return true;
  } catch {
    return false;
  }
}

function under(root: string, value: string): string {
  return real(path.resolve(path.isAbsolute(value) ? value : path.join(root, value)));
}

/**
 * `file` through every link on its way, as the resolver reports an importer, so a root under a
 * link (`/tmp`) still holds the files it reaches; a part not yet written keeps its name.
 */
function real(file: string): string {
  try {
    return realpathSync(file);
  } catch {
    const parent = path.dirname(file);
    return parent === file ? file : path.join(real(parent), path.basename(file));
  }
}

function inside(file: string, dir: string): boolean {
  const relative = path.relative(dir, file);
  return relative === "" || (!relative.startsWith("..") && !path.isAbsolute(relative));
}

function posix(value: string): string {
  return value.split(path.sep).join("/");
}
