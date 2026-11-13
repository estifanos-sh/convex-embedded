import { EmbeddedDefinitionError } from "../lib/error";
import { realpathSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { Worker } from "node:worker_threads";

import { record } from "../lib/record";
import type { EmbeddedSchemaAnalysis } from "../schema/define";
import type { Project } from "./project";
import { Resolver } from "./resolver";

/** One Convex function: replicated when an embedded builder stamped it, hosted otherwise. */
export interface Registration {
  kind: "query" | "mutation" | "action";
  placement: "replicated" | "remote";
  visibility: "public" | "internal";
}

/** One Convex module as evaluating it found it. */
export interface EvaluatedModule {
  registrations: Record<string, Registration>;
  /** The placement analysis of the module's default export, when it is an embedded schema. */
  analysis?: EmbeddedSchemaAnalysis;
}

type WorkerResult = { file: string; module: EvaluatedModule } | { file: string; failure: string };

/** One bundled entry the worker imports, by the project file it was built from. */
interface Entry {
  file: string;
  url: string;
}

interface ResolveArgs {
  path: string;
  importer: string;
  resolveDir: string;
  kind: string;
  pluginData?: unknown;
}

type ResolveResult = { path: string; external?: boolean; namespace?: string };

interface PluginBuild {
  onResolve(
    options: { filter: RegExp },
    callback: (args: ResolveArgs) => Promise<ResolveResult | undefined>,
  ): void;
  onLoad(
    options: { filter: RegExp; namespace: string },
    callback: () => { contents: string; loader: "js"; resolveDir?: string },
  ): void;
  resolve(
    specifier: string,
    options: { kind: string; pluginData: unknown; resolveDir: string },
  ): Promise<{ path: string; errors: readonly unknown[] }>;
}

interface Metafile {
  inputs: Record<string, { format?: string }>;
  outputs: Record<string, { entryPoint?: string }>;
}

/** The part of esbuild's API the evaluation uses. */
interface Esbuild {
  build(options: {
    absWorkingDir: string;
    bundle: true;
    conditions: string[];
    define: Record<string, string>;
    entryPoints: string[];
    format: "esm";
    logLevel: "silent";
    mainFields: string[];
    metafile: true;
    outbase: string;
    outdir: string;
    platform: "node";
    plugins: Array<{ name: string; setup(build: PluginBuild): void }>;
    splitting: boolean;
    target: "esnext";
    write: boolean;
  }): Promise<{ metafile: Metafile }>;
}

const CONTRACT = "convex-embedded-contract";
const BUILDERS = "convex-embedded-builders";
const NODE_MODULES = `${path.sep}node_modules${path.sep}`;
/** The checked-in contract, which the modules under evaluation may import before it exists. */
const CONTRACT_STUB = "export const embeddedManifest = {}; export const local = undefined;";

/**
 * What the worker runs: imports each bundled entry and reads what its exports were stamped
 * with. It runs this function's source text, so it names no import of this module.
 */
function workerMain(): void {
  const { parentPort, workerData } = process.getBuiltinModule("node:worker_threads");
  const entries: Entry[] = workerData;
  const registration = (value: unknown): Registration | undefined => {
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
    const declared = field("__embeddedPlacement");
    if (declared === "transport") return undefined;
    const placement = declared === "replicated" ? "replicated" : "remote";
    return {
      kind,
      placement,
      visibility: field("isInternal") === true ? "internal" : "public",
    };
  };
  // The worker runs this function's own source; a test or build transform may rewrite a literal
  // `import()` in it, so the native import is spelled where no transform reads it.
  const load = new Function("url", "return import(url);");
  const run = async (): Promise<void> => {
    const results: WorkerResult[] = [];
    for (const { file, url } of entries) {
      try {
        const namespace: Record<string, unknown> = await load(url);
        const module: EvaluatedModule = { registrations: {} };
        const exported = namespace.default;
        if (typeof exported === "object" && exported !== null) {
          const analysis = Reflect.get(exported, "analysis");
          if (analysis !== undefined) module.analysis = analysis;
        }
        for (const [name, value] of Object.entries(namespace)) {
          const found = registration(value);
          if (found !== undefined) module.registrations[name] = found;
        }
        results.push({ file, module });
      } catch (error) {
        results.push({
          file,
          failure: error instanceof Error ? (error.stack ?? error.message) : String(error),
        });
      }
    }
    parentPort?.postMessage(results);
  };
  void run();
}

/**
 * The registrations every Convex module exports, read as a deployment reads them: bundled by
 * Convex's own esbuild, so evaluation admits exactly the syntax a deployment admits, then
 * imported in a worker of their own. Project files and workspace packages are compiled into the
 * bundle and every installed package stays external at the file it resolves to; the generated
 * contract is a stub, and `process.env.NODE_ENV` is `"production"` as Convex defines it. Every
 * project file the modules reach is an entry too: a device module may import a helper that
 * registers a hosted function, and the host cannot see that placement from the outside. It needs
 * no loader hook of the host, so Node and Bun evaluate alike.
 */
export class Evaluator {
  readonly modules = new Map<string, EvaluatedModule>();
  /** The error message of each module that could not be imported. */
  readonly failures = new Map<string, string>();
  private readonly esbuild: Esbuild;
  private readonly realRoot: string;
  /** Marks a resolution the hook asks esbuild for itself, which the hook then passes on. */
  private readonly nested = {};

  /**
   * @param project The project whose modules are evaluated, which names the generated contract
   * and builders they import; none for the schema, which imports neither.
   */
  private constructor(
    private readonly root: string,
    private readonly resolver: Resolver,
    private readonly project?: Project,
  ) {
    this.esbuild = Evaluator.esbuild(root);
    this.realRoot = realpathSync.native(root);
  }

  static async open(project: Project, resolver: Resolver, files: string[]): Promise<Evaluator> {
    const evaluator = new Evaluator(project.root, resolver, project);
    if (files.length > 0) await evaluator.evaluate(files);
    return evaluator;
  }

  /**
   * The placement analysis of the schema at `file`, evaluated as the modules are, so it may import
   * what a deployment's bundle of it may.
   *
   * @throws `EMBEDDED_DEFINITION` if it fails to evaluate or its default export is not a
   * `defineEmbeddedSchema` schema.
   */
  static async schema(root: string, file: string): Promise<EmbeddedSchemaAnalysis> {
    const evaluator = new Evaluator(root, new Resolver());
    await evaluator.evaluate([file]);
    const failure = evaluator.failures.get(file);
    if (failure !== undefined)
      throw new EmbeddedDefinitionError(`Convex schema ${file} failed to evaluate:\n${failure}`);
    const analysis = evaluator.modules.get(file)?.analysis;
    if (analysis === undefined)
      throw new EmbeddedDefinitionError(
        `Convex schema ${file} must export the schema defineEmbeddedSchema returns as its default`,
      );
    return analysis;
  }

  /**
   * Convex bundles its functions with esbuild, which every project with `convex` installed
   * carries; the project's copy, else the one beside this package.
   */
  private static esbuild(root: string): Esbuild {
    const { createRequire } = nodeModule();
    for (const from of [path.join(root, "package.json"), fileURLToPath(import.meta.url)]) {
      try {
        return createRequire(createRequire(from).resolve("convex/package.json"))("esbuild");
      } catch {}
    }
    throw new EmbeddedDefinitionError("Convex module evaluation needs the convex package");
  }

  private async evaluate(files: readonly string[]): Promise<void> {
    const outdir = await mkdtemp(path.join(tmpdir(), "convex-embedded-evaluate-"));
    let results: WorkerResult[];
    try {
      const named = new Set(files);
      const reached = this.reached((await this.bundle(files, outdir, false)).metafile);
      const entries = [...files, ...reached.filter((file) => !named.has(file))];
      results = await Evaluator.run(
        this.entries((await this.bundle(entries, outdir, true)).metafile),
      );
    } catch (error) {
      if (!Array.isArray(record(error)?.errors) || !(error instanceof Error)) throw error;
      results = files.map((file) => ({ failure: error.message, file }));
    } finally {
      await rm(outdir, { force: true, recursive: true });
    }
    for (const result of results) {
      if ("module" in result) this.modules.set(result.file, result.module);
      else this.failures.set(result.file, result.failure);
    }
  }

  private bundle(
    entryPoints: readonly string[],
    outdir: string,
    write: boolean,
  ): Promise<{ metafile: Metafile }> {
    const { root } = this;
    return this.esbuild.build({
      absWorkingDir: root,
      bundle: true,
      conditions: [],
      define: { "process.env.NODE_ENV": '"production"' },
      entryPoints: [...entryPoints],
      format: "esm",
      logLevel: "silent",
      mainFields: ["main"],
      metafile: true,
      outbase: root,
      outdir,
      platform: "node",
      plugins: [{ name: "convex-embedded-evaluate", setup: (build) => this.setup(build) }],
      splitting: write,
      target: "esnext",
      write,
    });
  }

  /**
   * The code files under the project's root a bundle compiled in; esbuild reports a `format` for
   * the modules it parsed as JavaScript alone, and inlines the rest (JSON, text) as data.
   */
  private reached({ inputs }: Metafile): string[] {
    return Object.entries(inputs)
      .filter(
        ([input, { format }]) =>
          format !== undefined &&
          !input.startsWith(`${CONTRACT}:`) &&
          !input.startsWith(`${BUILDERS}:`),
      )
      .map(([input]) => this.spelled(path.resolve(this.root, input)))
      .filter((file) => file.startsWith(this.root) && !file.includes(NODE_MODULES));
  }

  /** Each entry a written bundle holds, by the project file it was built from. */
  private entries({ outputs }: Metafile): Entry[] {
    const { root } = this;
    return Object.entries(outputs).flatMap(([output, { entryPoint }]) =>
      entryPoint === undefined
        ? []
        : [
            {
              file: this.spelled(path.resolve(root, entryPoint)),
              url: pathToFileURL(path.resolve(root, output)).href,
            },
          ],
    );
  }

  private setup(build: PluginBuild): void {
    build.onResolve({ filter: /.*/ }, async (args) => {
      if (args.pluginData === this.nested || args.kind === "entry-point") return undefined;
      const { importer, kind, resolveDir, path: specifier } = args;
      if (specifier.startsWith("data:") || nodeModule().isBuiltin(specifier))
        return { external: true, path: specifier };
      const { project } = this;
      if (project !== undefined && (specifier.startsWith(".") || path.isAbsolute(specifier))) {
        const target = this.spelled(path.resolve(resolveDir, specifier));
        const generated = stem(project.generatedPath);
        // `./embedded.generated` names the contract with no extension, which `stem` would strip.
        if (target === generated || stem(target) === generated)
          return { namespace: CONTRACT, path: project.generatedPath };
        if (project.builders(importer, specifier) !== undefined)
          return { namespace: BUILDERS, path: target };
      }
      const { covered, file } = this.resolver.locate(importer, specifier);
      if (file !== undefined) return source(file);
      if (covered) return undefined;
      for (const from of [resolveDir, path.dirname(fileURLToPath(import.meta.url))]) {
        const resolved = await build.resolve(specifier, {
          kind,
          pluginData: this.nested,
          resolveDir: from,
        });
        if (resolved.errors.length === 0)
          return { external: true, path: pathToFileURL(resolved.path).href };
      }
      return undefined;
    });
    build.onLoad({ filter: /.*/, namespace: CONTRACT }, () => ({
      contents: CONTRACT_STUB,
      loader: "js",
    }));
    // A module's generated builders, which the bundler writes from what this evaluation finds:
    // the builders over the schema's analysis alone, which register a function as the generated
    // ones do.
    const { project } = this;
    if (project === undefined) return;
    build.onLoad({ filter: /.*/, namespace: BUILDERS }, () => ({
      contents: `import { Module } from "@estifanos-sh/convex-embedded/internal/replicated";
export const { replicated, revisions } = new Module({
  component: {},
  analysis: ${JSON.stringify(JSON.stringify(project.analysis))},
});
`,
      loader: "js",
      resolveDir: project.convexDir,
    }));
  }

  /** esbuild names a file by its real path; the project names it by the root it was given. */
  private spelled(file: string): string {
    return file.startsWith(this.realRoot)
      ? `${this.root}${file.slice(this.realRoot.length)}`
      : file;
  }

  private static run(entries: readonly Entry[]): Promise<WorkerResult[]> {
    // The worker runs these functions' own source, so a transpiler's `__name` helper is supplied.
    const script = ["const __name = (fn) => fn;", workerMain.toString()].join("\n");
    return new Promise<WorkerResult[]>((resolve, reject) => {
      const worker = new Worker(`${script}\nworkerMain();`, { eval: true, workerData: entries });
      worker.once("message", (message: WorkerResult[]) => resolve(message));
      worker.once("error", reject);
      worker.once("exit", (code) => {
        if (code !== 0)
          reject(new EmbeddedDefinitionError(`Convex module evaluation exited with code ${code}`));
      });
    });
  }
}

/** A project source is compiled in; one installed as a package is imported where it lies. */
function source(file: string): ResolveResult {
  return file.includes(NODE_MODULES)
    ? { external: true, path: pathToFileURL(file).href }
    : { path: file };
}

/**
 * `node:module`, reached at run time: a static import of it lands in the package's shared runtime
 * chunk, which the deployment's bundle of the component would then import.
 */
function nodeModule(): typeof import("node:module") {
  return process.getBuiltinModule("node:module");
}

function stem(file: string): string {
  return file.replace(/\.[^./]+$/, "");
}
