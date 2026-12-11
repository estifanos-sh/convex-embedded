import { EmbeddedDefinitionError } from "../lib/error";
import { realpathSync } from "node:fs";
import path from "node:path";
import { ResolverFactory, type NapiResolveOptions } from "oxc-resolver";
import type { Evaluated, Reached, Spelled } from "../../../../docs/spec/runtime/bundler.yaml";

/** {@link Evaluated} */
const RESOLUTION = {
  builtinModules: true,
  conditionNames: ["node", "import"],
  extensionAlias: {
    ".cjs": [".cjs", ".cts"],
    ".js": [".js", ".ts", ".tsx"],
    ".jsx": [".jsx", ".tsx"],
    ".mjs": [".mjs", ".mts"],
  },
  extensions: [".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".json"],
  // docs/spec/runtime/bundler.yaml, Evaluated
  symlinks: false,
  tsconfig: "auto",
} satisfies NapiResolveOptions;

const NODE_MODULES = `${path.sep}node_modules${path.sep}`;

/** {@link Evaluated} */
export class Resolver {
  readonly #factory = new ResolverFactory(RESOLUTION);

  /** {@link Evaluated} {@link Reached} */
  locate(importer: string, specifier: string): { covered: boolean; file: string | undefined } {
    const covered =
      specifier.startsWith(".") || specifier.startsWith("#") || path.isAbsolute(specifier);
    const { builtin, path: file } = this.#factory.resolveFileSync(importer, specifier);
    if (builtin !== undefined) return { covered: false, file: undefined };
    if (covered || file === undefined || !file.includes(NODE_MODULES)) return { covered, file };
    const real = realpathSync.native(file);
    return { covered, file: real.includes(NODE_MODULES) ? undefined : real };
  }

  /** {@link Spelled} */
  linked(importer: string, specifier: string): boolean {
    if (specifier.startsWith(".") || specifier.startsWith("#") || path.isAbsolute(specifier))
      return false;
    const { path: file } = this.#factory.resolveFileSync(importer, specifier);
    return file?.includes(NODE_MODULES) === true;
  }

  /** {@link Evaluated} */
  file(importer: string, specifier: string): string | undefined {
    const { builtin, path: file } = this.#factory.resolveFileSync(importer, specifier);
    return builtin === undefined ? file : undefined;
  }

  /** {@link Reached} */
  resolve(importer: string, specifier: string): string | undefined {
    const { covered, file } = this.locate(importer, specifier);
    if (covered && file === undefined) {
      throw new EmbeddedDefinitionError(
        `Could not resolve project import ${JSON.stringify(specifier)} from ${importer}`,
      );
    }
    return file;
  }
}
