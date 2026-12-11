import { EmbeddedDefinitionError } from "../lib/error";
import { readFileSync, statSync } from "node:fs";
import path from "node:path";

import { record } from "../lib/record";
import type { EmbeddedSchema } from "../schema/define";
import { Evaluator } from "./evaluate";
import { Project, type ProjectInput } from "./project";
import type { Found } from "../../../../docs/spec/runtime/bundler.yaml";

/** {@link Found} */
export type Layout = Omit<ProjectInput, "analysis" | "root">;

/** {@link Found} */
export interface ApplicationInput extends Layout {
  root?: string;
  /** {@link Found} */
  schema?: EmbeddedSchema;
}

/** {@link Found} */
const FUNCTIONS = "convex/";
const LOCAL = "local";

/** {@link Found} */
export class Application {
  readonly root: string;
  readonly convexDir: string;
  readonly localDirs: readonly string[];
  /** {@link Found} */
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

  /** {@link Found} */
  reads(file: string): boolean {
    return this.decisive.some(
      (decisive) => file === decisive || file.startsWith(decisive + path.sep),
    );
  }

  /** {@link Found} */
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

  /** {@link Found} */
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

/** {@link Found} */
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
