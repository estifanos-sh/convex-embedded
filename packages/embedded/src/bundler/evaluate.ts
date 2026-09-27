import { EmbeddedDefinitionError } from "../lib/error";
import { Worker } from "node:worker_threads";

import type { DisclosureMap } from "../schema/disclosure";
import type { Project } from "./project";
import type { Resolver } from "./resolver";

/** The `paths` and `baseUrl` of a project's `tsconfig.json`, as its imports resolve through them. */
export interface ProjectResolver {
  baseUrl?: string;
  paths: Array<{ pattern: string; targets: string[] }>;
}

/**
 * The project source file `base` names: itself, or with a source extension, or its directory
 * index; a `.js` spelling also finds the TypeScript source it compiles from.
 *
 * Shared with the evaluation worker, so it reaches Node through `process.getBuiltinModule` and
 * names no import of this module.
 */
export function sourcePath(base: string): string | undefined {
  const { statSync } = process.getBuiltinModule("node:fs");
  const path = process.getBuiltinModule("node:path");
  const extensions = [".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".json"];
  const candidates: string[] = [base];
  const extension = path.extname(base);
  if ([".js", ".jsx", ".mjs", ".cjs"].includes(extension)) {
    const stem = base.slice(0, -extension.length);
    for (const sourceExtension of [".ts", ".tsx", ".mts", ".cts"]) {
      candidates.push(`${stem}${sourceExtension}`);
    }
  } else if (!extensions.includes(extension)) {
    for (const sourceExtension of extensions) {
      candidates.push(`${base}${sourceExtension}`, path.join(base, `index${sourceExtension}`));
    }
  }
  for (const candidate of candidates) {
    try {
      if (statSync(candidate).isFile()) return path.resolve(candidate);
    } catch {}
  }
  return undefined;
}

/**
 * The project file `specifier` imports from `importer`: relative and absolute specifiers, and
 * bare ones a tsconfig `paths` alias or `baseUrl` covers. `undefined` for a package import, or a
 * covered specifier that names no file.
 */
export function projectImport(
  importer: string,
  specifier: string,
  resolver: ProjectResolver,
): { covered: boolean; file: string | undefined } {
  const path = process.getBuiltinModule("node:path");
  if (specifier.startsWith("node:") || specifier.startsWith("data:")) {
    return { covered: false, file: undefined };
  }
  const bases: string[] = [];
  let covered = specifier.startsWith(".") || path.isAbsolute(specifier);
  if (specifier.startsWith(".")) {
    bases.push(path.resolve(path.dirname(importer), specifier));
  } else if (path.isAbsolute(specifier)) {
    bases.push(path.resolve(specifier));
  } else {
    for (const alias of resolver.paths) {
      const wildcard = alias.pattern.indexOf("*");
      const prefix = wildcard === -1 ? alias.pattern : alias.pattern.slice(0, wildcard);
      const suffix = wildcard === -1 ? "" : alias.pattern.slice(wildcard + 1);
      const matches =
        wildcard === -1
          ? alias.pattern === specifier
          : specifier.startsWith(prefix) && specifier.endsWith(suffix);
      if (!matches) continue;
      covered = true;
      const captured = specifier.slice(prefix.length, specifier.length - suffix.length);
      for (const target of alias.targets) bases.push(target.replaceAll("*", captured));
    }
    if (!covered && resolver.baseUrl !== undefined) {
      const base = path.resolve(resolver.baseUrl, specifier);
      if (sourcePath(base) !== undefined) bases.push(base);
    }
  }
  for (const base of bases) {
    const file = sourcePath(base);
    if (file !== undefined) return { covered, file };
  }
  return { covered, file: undefined };
}

/** One embedded function as the builder that registered it stamped it. */
export interface Registration {
  kind: "query" | "mutation" | "action";
  placement: "replicated" | "remote";
  visibility: "public" | "internal";
  merge?: DisclosureMap;
}

/** One Convex module as evaluating it found it. */
export interface EvaluatedModule {
  /** Every export name, registered or not. */
  exports: string[];
  registrations: Record<string, Registration>;
  /** Exports that are Convex functions registered by something other than an embedded builder. */
  plain: string[];
}

interface WorkerData {
  fallback: string;
  files: string[];
  /** The checked-in contract, which the modules under evaluation may import before it exists. */
  generatedPath: string;
  resolver: ProjectResolver;
  root: string;
}

type WorkerResult = { file: string; module: EvaluatedModule } | { file: string; failure: string };

/**
 * What the worker runs: Node's own loader, taught the project's import spellings and Convex's
 * own transpilation, imports each Convex module and reads what its exports were stamped with.
 */
function workerMain(): void {
  const { registerHooks, createRequire } = process.getBuiltinModule("node:module");
  const { parentPort, workerData } = process.getBuiltinModule("node:worker_threads");
  const { fileURLToPath, pathToFileURL } = process.getBuiltinModule("node:url");
  const { readFileSync, realpathSync } = process.getBuiltinModule("node:fs");
  const path = process.getBuiltinModule("node:path");
  const data: WorkerData = workerData;
  const realRoot = realpathSync.native(data.root);
  // Node loads a file by its real path; the host names project files by the root it was given.
  const spelled = (file: string): string =>
    file.startsWith(realRoot) ? `${data.root}${file.slice(realRoot.length)}` : file;
  const inside = (file: string): boolean =>
    spelled(file).startsWith(data.root) && !file.includes("/node_modules/");
  const stem = (file: string): string => file.replace(/\.[^./]+$/, "");
  const loaded = new Set<string>();
  type Transpiler = { transformSync(source: string, options: object): { code: string } };
  let transpiler: Transpiler | undefined;
  // Convex bundles its functions with esbuild, which every project with `convex` installed
  // carries; using it here admits exactly the syntax a deployment admits.
  const transpile = (file: string, source: string): string => {
    const esbuild: Transpiler =
      transpiler ??
      [pathToFileURL(file).href, data.fallback]
        .flatMap((from) => {
          try {
            return [createRequire(createRequire(from).resolve("convex/package.json"))("esbuild")];
          } catch {
            return [];
          }
        })
        .at(0);
    // The worker runs this function's source text, so it imports nothing; the host answers the
    // failure it reports as a typed definition error.
    // ast-grep-ignore: no-untyped-error
    if (esbuild === undefined) throw new Error("Convex module evaluation needs the convex package");
    transpiler = esbuild;
    return esbuild.transformSync(source, {
      format: file.endsWith(".cts") ? "cjs" : "esm",
      loader: file.endsWith("x") ? "tsx" : "ts",
      sourcefile: file,
      target: "esnext",
    }).code;
  };
  registerHooks({
    resolve(specifier, context, next) {
      const parent = context.parentURL;
      const importer = parent?.startsWith("file:") ? fileURLToPath(parent) : undefined;
      if (importer !== undefined && specifier.startsWith(".")) {
        const target = spelled(path.resolve(path.dirname(importer), specifier));
        if (stem(target) === stem(data.generatedPath)) {
          return {
            shortCircuit: true,
            url: "data:text/javascript,export const embeddedManifest = {}; export const local = undefined;",
          };
        }
      }
      try {
        return next(specifier, context);
      } catch (error) {
        const parent = context.parentURL;
        const importer = parent?.startsWith("file:") ? fileURLToPath(parent) : undefined;
        if (importer !== undefined) {
          const { covered, file } = projectImport(importer, specifier, data.resolver);
          if (file !== undefined) return { shortCircuit: true, url: pathToFileURL(file).href };
          if (!covered) return next(specifier, { ...context, parentURL: data.fallback });
        }
        throw error;
      }
    },
    load(url, context, next) {
      const file = url.startsWith("file:") ? fileURLToPath(url) : undefined;
      if (file === undefined || !inside(file)) return next(url, context);
      loaded.add(spelled(file));
      if (!/\.(?:[mc]?ts|[jt]sx)$/.test(file)) return next(url, context);
      return {
        format: file.endsWith(".cts") ? "commonjs" : "module",
        shortCircuit: true,
        source: transpile(file, readFileSync(file, "utf8")),
      };
    },
  });
  const registration = (value: unknown): Registration | "plain" | undefined => {
    if (typeof value !== "function") return undefined;
    const field = (key: string): unknown => Reflect.get(value, key);
    const kind =
      field("isQuery") === true
        ? "query"
        : field("isMutation") === true
          ? "mutation"
          : field("isAction") === true
            ? "action"
            : undefined;
    if (kind === undefined) return undefined;
    const placement = field("__embeddedPlacement");
    if (placement !== "replicated" && placement !== "remote") return "plain";
    const merge = field("__embeddedMergeDisclosure");
    return {
      kind,
      placement,
      visibility: field("isInternal") === true ? "internal" : "public",
      ...(merge === undefined ? {} : { merge: JSON.parse(JSON.stringify(merge)) }),
    };
  };
  // The worker runs this function's own source; a test or build transform may rewrite a literal
  // `import()` in it, so the native import is spelled where no transform reads it.
  const load = new Function("url", "return import(url);");
  const results: WorkerResult[] = [];
  const read = async (file: string): Promise<void> => {
    try {
      const namespace: Record<string, unknown> = await load(pathToFileURL(file).href);
      const module: EvaluatedModule = { exports: [], plain: [], registrations: {} };
      for (const [name, value] of Object.entries(namespace)) {
        module.exports.push(name);
        const found = registration(value);
        if (found === "plain") module.plain.push(name);
        else if (found !== undefined) module.registrations[name] = found;
      }
      results.push({ file, module });
    } catch (error) {
      results.push({
        file,
        failure: error instanceof Error ? (error.stack ?? error.message) : String(error),
      });
    }
  };
  // Every project file the modules reached is reported too: a device module may import a helper
  // that registers a remote function, and the host cannot see that placement from the outside.
  const run = async (): Promise<void> => {
    for (const file of data.files) await read(file);
    for (const file of loaded) if (!data.files.includes(file)) await read(file);
    parentPort?.postMessage(results);
  };
  void run();
}

/** The registrations every Convex module exports, read by importing it in its own worker. */
export class Evaluator {
  readonly modules = new Map<string, EvaluatedModule>();
  /** The error message of each module that could not be imported. */
  readonly failures = new Map<string, string>();

  constructor(results: readonly WorkerResult[]) {
    for (const result of results) {
      if ("module" in result) this.modules.set(result.file, result.module);
      else this.failures.set(result.file, result.failure);
    }
  }

  static async open(project: Project, resolver: Resolver, files: string[]): Promise<Evaluator> {
    if (files.length === 0) return new Evaluator([]);
    const data: WorkerData = {
      fallback: import.meta.url,
      files,
      generatedPath: project.generatedPath,
      resolver: resolver.data,
      root: project.root,
    };
    // The worker runs these functions' own source, so a transpiler's `__name` helper is supplied.
    const script = [
      "const __name = (fn) => fn;",
      ...[sourcePath, projectImport, workerMain].map((fn) => fn.toString()),
    ].join("\n");
    const results = await new Promise<WorkerResult[]>((resolve, reject) => {
      const worker = new Worker(`${script}\nworkerMain();`, { eval: true, workerData: data });
      worker.once("message", (message: WorkerResult[]) => resolve(message));
      worker.once("error", reject);
      worker.once("exit", (code) => {
        if (code !== 0)
          reject(new EmbeddedDefinitionError(`Convex module evaluation exited with code ${code}`));
      });
    });
    return new Evaluator(results);
  }
}
