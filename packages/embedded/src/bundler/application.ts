import { EmbeddedDefinitionError } from "../lib/error";
import { readFileSync, statSync } from "node:fs";
import path from "node:path";

import { record } from "../lib/record";
import type { EmbeddedSchema } from "../schema/define";
import { Evaluator } from "./evaluate";
import { Project, type ProjectInput } from "./project";

/** Where the application's sources live, as a bundler configuration names them. */
export type Layout = Omit<ProjectInput, "analysis" | "root">;

/** What a bundler configuration may name of the application, each overriding what is found. */
export interface ApplicationInput extends Layout {
  root?: string;
  /** The default export of the schema; evaluated from the functions directory when absent. */
  schema?: EmbeddedSchema;
}

/** Convex's CLI's functions directory without a `convex.json` (`DEFAULT_FUNCTIONS_PATH`). */
const FUNCTIONS = "convex/";
const LOCAL = "local";

/**
 * One application as every adapter finds it, the Swift and Gradle plugins too. Its functions
 * directory is the one Convex's CLI deploys from the root (`readProjectConfig` in convex's
 * `src/cli/lib/config.ts`): `convex.json`'s `functions` there, else `convex/`, or `src/convex/`
 * when `package.json` depends on `react-scripts`. Its schema is that directory's `schema.ts`, and
 * its device-only functions are `local/` beside that directory when it exists, so every host that
 * shares a `convex.json` finds the same application. Each option a configuration names overrides
 * what is found.
 */
export class Application {
  readonly root: string;
  readonly convexDir: string;
  readonly localDirs: readonly string[];
  /** The files whose change can move what is found. */
  private readonly decisive: readonly string[];

  constructor(
    private readonly input: ApplicationInput,
    root: string,
  ) {
    this.root = path.resolve(input.root ?? root);
    this.convexDir = path.resolve(this.root, input.convexDir ?? Application.functions(this.root));
    const beside = path.resolve(this.convexDir, "..", LOCAL);
    const local = input.local ?? (directory(beside) ? beside : []);
    this.localDirs = [local].flat().map((dir) => path.resolve(this.root, dir));
    this.decisive = [
      path.join(this.root, "convex.json"),
      path.join(this.root, "package.json"),
      ...(input.local === undefined && this.localDirs.length === 0 ? [beside] : []),
    ];
  }

  /**
   * Whether a change to `file` can move what is found: `convex.json` or `package.json` at the
   * root, or a file under a `local/` that did not exist when this was found.
   */
  reads(file: string): boolean {
    return this.decisive.some(
      (decisive) => file === decisive || file.startsWith(decisive + path.sep),
    );
  }

  /** Whether `file` lies in the application: under its root, its functions or device-only directories, outside `node_modules`. */
  holds(file: string): boolean {
    return [this.root, this.convexDir, ...this.localDirs].some((dir) => {
      const relative = path.relative(dir, file);
      return (
        relative !== "" &&
        !relative.startsWith("..") &&
        !path.isAbsolute(relative) &&
        !relative.split(path.sep).includes("node_modules")
      );
    });
  }

  /** The project, its schema evaluated afresh unless the configuration hands it. */
  async project(): Promise<Project> {
    const { schema, ...layout } = this.input;
    const analysis =
      schema?.analysis ??
      (await Evaluator.schema(
        this.root,
        path.resolve(this.convexDir, layout.schemaPath ?? "schema.ts"),
      ));
    return new Project({
      ...layout,
      analysis,
      convexDir: this.convexDir,
      local: [...this.localDirs],
      root: this.root,
    });
  }

  private static functions(root: string): string {
    const config = json(path.join(root, "convex.json"));
    if (config === undefined) {
      const manifest = record(json(path.join(root, "package.json")));
      const dependencies = {
        ...record(manifest?.dependencies),
        ...record(manifest?.devDependencies),
      };
      return "react-scripts" in dependencies ? `src/${FUNCTIONS}` : FUNCTIONS;
    }
    const functions = record(config)?.functions ?? FUNCTIONS;
    if (typeof functions !== "string")
      throw new EmbeddedDefinitionError(
        `\`convex.json\` in ${root}: Expected functions to be a string`,
      );
    return functions;
  }
}

/** The JSON at `file`, `undefined` when there is none; a file that is not JSON is refused. */
function json(file: string): unknown {
  let source: string;
  try {
    source = readFileSync(file, "utf8");
  } catch {
    return undefined;
  }
  try {
    return JSON.parse(source);
  } catch (error) {
    throw new EmbeddedDefinitionError(`Parsing "${file}" failed: ${String(error)}`);
  }
}

function directory(dir: string): boolean {
  return statSync(dir, { throwIfNoEntry: false })?.isDirectory() ?? false;
}
