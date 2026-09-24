import { parseSync, type ExportExportName, type Statement } from "oxc-parser";

/** One named re-export statement: the names it re-exports and the specifier they come from. */
export interface Reexport {
  names: Array<[source: string, exported: string]>;
  specifier: string;
}

/**
 * What a module's text says about its shape, read without evaluating it: device-only modules
 * never run at build time, so their exports and setup registrations are read here.
 */
export class Lexical {
  /** Whether the module opens with a `"use node"` directive. */
  readonly node: boolean;
  /** Every static or dynamic import specifier, in source order. */
  readonly imports: ReadonlyArray<{ specifier: string; type: boolean }>;
  /** Every exported name with the local binding it exports, sorted by exported name. */
  readonly exports: ReadonlyArray<[name: string, binding: string]>;
  /** The exported names bound to a `local.internalAction(...)` registration. */
  readonly setups: ReadonlySet<string>;
  readonly reexports: readonly Reexport[];
  /** Whether the module re-exports another with `export *`. */
  readonly star: boolean;

  private constructor(
    readonly source: string,
    file: string,
  ) {
    const { module, program } = parseSync(file, source);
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
    const exports = new Map<string, string>();
    const reexports: Reexport[] = [];
    let star = false;
    for (const statement of module.staticExports) {
      const names: Reexport["names"] = [];
      for (const entry of statement.entries) {
        if (entry.isType) continue;
        if (entry.importName.kind === "All" || entry.importName.kind === "AllButDefault") {
          star = true;
        }
        const exported = named(entry.exportName);
        if (exported === undefined) continue;
        exports.set(exported, named(entry.localName) ?? exported);
        const imported = named(entry.importName);
        if (entry.moduleRequest && imported !== undefined) names.push([imported, exported]);
      }
      const [first] = statement.entries;
      if (names.length > 0 && first?.moduleRequest) {
        reexports.push({ names, specifier: first.moduleRequest.value });
      }
    }
    this.exports = [...exports].sort(([left], [right]) =>
      left < right ? -1 : left > right ? 1 : 0,
    );
    this.reexports = reexports;
    this.star = star;
    const bindings = new Set(program.body.flatMap(setupBindings));
    this.setups = new Set(
      this.exports.flatMap(([name, binding]) => (bindings.has(binding) ? [name] : [])),
    );
  }

  /** The module `source` describes, or `undefined` when it does not parse. */
  static decode(source: string, file: string): Lexical | undefined {
    return parseSync(file, source).errors.length === 0 ? new Lexical(source, file) : undefined;
  }
}

function named(name: ExportExportName | { kind: string; name: string | null }): string | undefined {
  return name.kind === "Name" && name.name !== null ? name.name : undefined;
}

/** The variable bindings a statement initializes with `local.internalAction(...)`. */
function setupBindings(statement: Statement): string[] {
  const declaration =
    statement.type === "ExportNamedDeclaration" ? statement.declaration : statement;
  if (declaration?.type !== "VariableDeclaration") return [];
  return declaration.declarations.flatMap(({ id, init }) =>
    id.type === "Identifier" &&
    init?.type === "CallExpression" &&
    init.callee.type === "MemberExpression" &&
    init.callee.object.type === "Identifier" &&
    init.callee.object.name === "local" &&
    init.callee.property.type === "Identifier" &&
    init.callee.property.name === "internalAction"
      ? [id.name]
      : [],
  );
}
