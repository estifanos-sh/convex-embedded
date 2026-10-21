import path from "node:path";

import { parseSync, type ExportExportName, type ParseResult } from "oxc-parser";

/**
 * What a module's text says about its shape, read without evaluating it: device-only modules
 * never run at build time, so their exports are read here.
 */
export class Lexical {
  /** Whether the module opens with a `"use node"` directive. */
  readonly node: boolean;
  /** Every static or dynamic import specifier, in source order. */
  readonly imports: ReadonlyArray<{ specifier: string; type: boolean }>;
  /** Every exported name, sorted. */
  readonly exports: readonly string[];
  /** Whether the module re-exports another with `export *`. */
  readonly star: boolean;

  private constructor(
    readonly source: string,
    { module, program }: ParseResult,
  ) {
    this.node = program.body.some(
      (statement) => statement.type === "ExpressionStatement" && statement.directive === "use node",
    );
    const imports = [
      ...module.staticImports.map((entry) => ({
        specifier: entry.moduleRequest.value,
        start: entry.start,
        type: entry.entries.length > 0 && entry.entries.every((name) => name.isType),
      })),
      ...module.staticExports.flatMap((statement) => {
        const [first] = statement.entries;
        return first?.moduleRequest
          ? [
              {
                specifier: first.moduleRequest.value,
                start: statement.start,
                type: statement.entries.every((name) => name.isType),
              },
            ]
          : [];
      }),
      ...module.dynamicImports.flatMap(({ moduleRequest, start }) => {
        const literal = source.slice(moduleRequest.start, moduleRequest.end);
        return /^["'].*["']$/s.test(literal)
          ? [{ specifier: literal.slice(1, -1), start, type: false }]
          : [];
      }),
    ];
    this.imports = imports
      .sort((left, right) => left.start - right.start)
      .map(({ specifier, type }) => ({ specifier, type }));
    const exports = new Set<string>();
    let star = false;
    for (const statement of module.staticExports) {
      for (const entry of statement.entries) {
        if (entry.isType) continue;
        if (entry.importName.kind === "All" || entry.importName.kind === "AllButDefault") {
          star = true;
        }
        const exported = named(entry.exportName);
        if (exported === undefined) continue;
        exports.add(exported);
      }
    }
    this.exports = [...exports].sort();
    this.star = star;
  }

  /**
   * The module `source` describes, or `undefined` when it does not parse. A JSON file is data:
   * a module with no imports or exports, which esbuild inlines where it is imported.
   */
  static decode(source: string, file: string): Lexical | undefined {
    if (path.extname(file) === ".json") return new Lexical(source, parseSync("data.js", ""));
    const parsed = parseSync(file, source);
    return parsed.errors.length === 0 ? new Lexical(source, parsed) : undefined;
  }
}

function named(name: ExportExportName): string | undefined {
  return name.kind === "Name" && name.name !== null ? name.name : undefined;
}
