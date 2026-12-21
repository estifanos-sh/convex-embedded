import { EmbeddedDefinitionError } from "../lib/error";
import { realpathSync, type Dirent } from "node:fs";
import { readFile, readdir, stat } from "node:fs/promises";
import path from "node:path";

import type { EmbeddedSchemaAnalysis } from "../schema/define";
import type { StoreSchema } from "../storage/types";
import { Transport } from "../server/transport";
import type {
  Entries,
  Evaluated,
  Found,
  Hashed,
  Reached,
  Rendered,
  Written,
} from "../../../../docs/spec/runtime/bundler.yaml";
import type { Device } from "../../../../docs/spec/runtime/local.yaml";

/** {@link Found} */
export interface ProjectInput {
  /** {@link Evaluated} */
  analysis: EmbeddedSchemaAnalysis;

  /** {@link Found} */
  root?: string;

  /** {@link Found} */
  convexDir?: string;

  /** {@link Found} */
  schemaPath?: string;

  /** {@link Found} {@link Device} */
  local?: string | string[];
}

/** {@link Rendered} */
export interface EmbeddedGeneratedSchema {
  /** {@link Rendered} */
  runtimeStoreSchema: StoreSchema;
}

/** {@link Written} */
const BUILDERS = "_embedded";
export const CONTRACT = "contract";
export const LOCAL = "local";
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

/** {@link Found} {@link Entries} */
export class Project {
  readonly analysis: EmbeddedSchemaAnalysis;
  readonly root: string;
  readonly convexDir: string;
  readonly schemaPath: string;
  readonly embeddedPath: string;
  readonly generatedPath: string;
  readonly localPath: string;
  /** {@link Written} */
  readonly transportDir: string;
  /** {@link Written} */
  readonly readDir: string;
  /** {@link Written} */
  readonly buildersDir: string;
  readonly localDirs: readonly string[];

  constructor(input: ProjectInput) {
    this.analysis = input.analysis;
    this.root = real(path.resolve(input.root ?? process.cwd()));
    this.convexDir = under(this.root, input.convexDir ?? "convex");
    this.schemaPath = under(this.convexDir, input.schemaPath ?? "schema.ts");
    this.embeddedPath = under(this.convexDir, "embedded.ts");
    this.transportDir = under(this.convexDir, Transport.MODULE);
    this.readDir = under(this.convexDir, Transport.READS);
    this.buildersDir = under(this.convexDir, BUILDERS);
    this.generatedPath = path.join(this.buildersDir, `${CONTRACT}.ts`);
    this.localPath = path.join(this.buildersDir, `${LOCAL}.ts`);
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

  /** {@link Entries} */
  static moduleId(dir: string, file: string): string {
    return posix(path.relative(dir, file)).replace(/\.[^.]+$/, "");
  }

  /** {@link Reached} */
  localModuleId(file: string): string | undefined {
    const dir = this.localDirs.find((localDir) => inside(file, localDir));
    return dir === undefined ? undefined : `local/${Project.moduleId(dir, file)}`;
  }

  /** {@link Reached} */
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

  /** {@link Written} */
  generated(importer: string, specifier: string): boolean {
    if (!specifier.startsWith(".") && !path.isAbsolute(specifier)) return false;
    const base = path.resolve(path.dirname(importer), specifier);
    return [this.generatedPath, this.localPath].some((file) => {
      if (base === file) return true;
      if (base.replace(/\.[^.]+$/, "") === file.replace(/\.[^.]+$/, "")) return true;
      return PROJECT_SOURCE_EXTENSIONS.some((extension) => `${base}${extension}` === file);
    });
  }

  /** {@link Hashed} */
  static codegen(this: void, file: string): boolean {
    return path.resolve(file).split(path.sep).includes("_generated");
  }

  /** {@link Entries} */
  convexModuleId(file: string): string | undefined {
    return inside(file, this.convexDir) ? Project.moduleId(this.convexDir, file) : undefined;
  }

  /** {@link Written} */
  buildersPath(moduleId: string): string {
    return path.join(this.buildersDir, `${moduleId}.ts`);
  }

  /** {@link Reached} */
  builders(importer: string, specifier: string): string | undefined {
    if (!specifier.startsWith(".") && !path.isAbsolute(specifier)) return undefined;
    const base = path.resolve(path.dirname(importer), specifier).replace(/\.[cm]?[jt]sx?$/, "");
    if (!inside(base, this.buildersDir) || base === this.buildersDir) return undefined;
    if (inside(base, this.transportDir) || inside(base, this.readDir)) return undefined;
    if (this.generated(importer, specifier)) return undefined;
    return posix(path.relative(this.buildersDir, base));
  }

  /** {@link Written} */
  generates(file: string): boolean {
    const resolved = path.resolve(file);
    return inside(resolved, this.transportDir) || inside(resolved, this.buildersDir);
  }

  /** {@link Found} */
  relative(file: string): string {
    return posix(path.relative(this.root, file));
  }

  /** {@link Reached} */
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

  /** {@link Entries} */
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

/** {@link Entries} */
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

/** {@link Found} */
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
