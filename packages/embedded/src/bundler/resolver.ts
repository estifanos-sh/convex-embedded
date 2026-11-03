import { EmbeddedDefinitionError } from "../lib/error";
import { realpathSync } from "node:fs";
import path from "node:path";
import { ResolverFactory, type NapiResolveOptions } from "oxc-resolver";

/**
 * As Convex's esbuild resolves: through each file's nearest `tsconfig.json` (its `extends`,
 * `paths` and `references`), the package `imports` and `exports` Node reads, and a `.js` spelling
 * of a TypeScript source.
 */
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
  // A project file keeps the spelling its root gives it, and a package stays under `node_modules`.
  symlinks: false,
  tsconfig: "auto",
} satisfies NapiResolveOptions;

const NODE_MODULES = `${path.sep}node_modules${path.sep}`;

/** How one project's import specifiers name its files. */
export class Resolver {
  readonly #factory = new ResolverFactory(RESOLUTION);

  /**
   * The project file `specifier` imports from `importer`, `undefined` for a package or a builtin.
   * `covered` when the specifier can only name a project file: relative, absolute, or `#`. A
   * package linked from outside every `node_modules` (a workspace package) is a project file at
   * its real path: Convex's esbuild bundles it, and its sources may be TypeScript Node cannot load.
   */
  locate(importer: string, specifier: string): { covered: boolean; file: string | undefined } {
    const covered =
      specifier.startsWith(".") || specifier.startsWith("#") || path.isAbsolute(specifier);
    const { builtin, path: file } = this.#factory.resolveFileSync(importer, specifier);
    if (builtin !== undefined) return { covered: false, file: undefined };
    if (covered || file === undefined || !file.includes(NODE_MODULES)) return { covered, file };
    const real = realpathSync.native(file);
    return { covered, file: real.includes(NODE_MODULES) ? undefined : real };
  }

  /**
   * Whether `specifier` from `importer` names a package linked into the workspace: a project file
   * by `locate`, yet another package's code rather than the application's.
   */
  linked(importer: string, specifier: string): boolean {
    if (specifier.startsWith(".") || specifier.startsWith("#") || path.isAbsolute(specifier))
      return false;
    const { path: file } = this.#factory.resolveFileSync(importer, specifier);
    return file?.includes(NODE_MODULES) === true;
  }

  /** The file `specifier` names from `importer`, a package's too; `undefined` for a builtin. */
  file(importer: string, specifier: string): string | undefined {
    const { builtin, path: file } = this.#factory.resolveFileSync(importer, specifier);
    return builtin === undefined ? file : undefined;
  }

  /**
   * The project file `specifier` names from `importer`, `undefined` for a package import.
   *
   * @throws When a relative, absolute, or `#` specifier names no file.
   */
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
