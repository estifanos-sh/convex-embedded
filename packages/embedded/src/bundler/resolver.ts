import { EmbeddedDefinitionError } from "../lib/error";
import { readFile } from "node:fs/promises";
import path from "node:path";

import { record } from "../lib/record";
import { projectImport, type ProjectResolver } from "./evaluate";

/** How one project's import specifiers name its files, read from its `tsconfig.json`. */
export class Resolver implements ProjectResolver {
  constructor(
    readonly paths: ProjectResolver["paths"],
    readonly baseUrl?: string,
  ) {}

  static async open(root: string): Promise<Resolver> {
    const configPath = path.join(root, "tsconfig.json");
    let compilerOptions: Record<string, unknown>;
    try {
      const config = record(JSON.parse(jsonc(await readFile(configPath, "utf8"))));
      compilerOptions = record(config?.compilerOptions) ?? {};
    } catch {
      return new Resolver([]);
    }
    const baseUrl =
      typeof compilerOptions.baseUrl === "string"
        ? path.resolve(path.dirname(configPath), compilerOptions.baseUrl)
        : path.dirname(configPath);
    const paths =
      typeof compilerOptions.paths === "object" && compilerOptions.paths !== null
        ? Object.entries(compilerOptions.paths).flatMap(([pattern, targets]) =>
            Array.isArray(targets) && targets.every((target) => typeof target === "string")
              ? [{ pattern, targets: targets.map((target) => path.resolve(baseUrl, target)) }]
              : [],
          )
        : [];
    return new Resolver(paths, baseUrl);
  }

  /** The plain record the evaluation worker receives. */
  get data(): ProjectResolver {
    return { baseUrl: this.baseUrl, paths: this.paths };
  }

  /**
   * The project file `specifier` names from `importer`, `undefined` for a package import.
   *
   * @throws When a relative, absolute, or aliased specifier names no file.
   */
  resolve(importer: string, specifier: string): string | undefined {
    const { covered, file } = projectImport(importer, specifier, this);
    if (covered && file === undefined) {
      throw new EmbeddedDefinitionError(
        `Could not resolve project import ${JSON.stringify(specifier)} from ${importer}`,
      );
    }
    return file;
  }
}

function jsonc(source: string): string {
  let output = "";
  let quote: '"' | undefined;
  for (let index = 0; index < source.length; index += 1) {
    const character = source.charAt(index);
    const next = source[index + 1];
    if (quote !== undefined) {
      output += character;
      if (character === "\\") {
        index += 1;
        output += source[index] ?? "";
      } else if (character === quote) {
        quote = undefined;
      }
      continue;
    }
    if (character === '"') {
      quote = character;
      output += character;
      continue;
    }
    if (character === "/" && next === "/") {
      index = source.indexOf("\n", index + 2);
      if (index === -1) break;
      output += "\n";
      continue;
    }
    if (character === "/" && next === "*") {
      const end = source.indexOf("*/", index + 2);
      index = end === -1 ? source.length : end + 1;
      continue;
    }
    output += character;
  }
  return output.replace(/,\s*([}\]])/g, "$1");
}
