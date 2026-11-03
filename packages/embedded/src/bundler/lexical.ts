import path from "node:path";

import { parseSync, type ExportExportName, type ParseResult } from "oxc-parser";

/**
 * What a module's text says about its shape, read without evaluating it: device-only modules
 * never run at build time, so their exports are read here.
 */
export class Lexical {
  /** Whether the module is ESM, by an `import`, an `export` or `import.meta`; else CommonJS. */
  readonly esm: boolean;
  /** Whether the module opens with a `"use node"` directive. */
  readonly node: boolean;
  /** Every static or dynamic import specifier, in source order. */
  readonly imports: ReadonlyArray<{ specifier: string; type: boolean }>;
  /** Every exported name, sorted. */
  readonly exports: readonly string[];
  /** Whether the module declares `export default`, which `exports` does not name. */
  readonly default: boolean;
  /** Whether the module re-exports another with `export *`. */
  readonly star: boolean;
  /** The specifiers of the modules `export * from` re-exports every name of but the default. */
  readonly stars: readonly string[];
  /**
   * The function references the module spells through `api` or `internal` from Convex's generated
   * `_generated/api`, each as the static path of its chain (`api.documents.read` is
   * `["documents", "read"]`), cut at its first computed segment. An empty path names every
   * function: a bare `api`, a namespace import of `_generated/api`, a re-export of it, or
   * `makeFunctionReference` given anything but a string literal. `anyApi` from `convex/server`
   * spells a chain as `api` does, and `makeFunctionReference("lib/notes:list")` names
   * `["lib", "notes", "list"]`.
   */
  readonly references: ReadonlyArray<readonly string[]>;

  private constructor(
    readonly source: string,
    { module, program }: ParseResult,
  ) {
    this.esm = module.hasModuleSyntax;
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
    let declared = false;
    const stars: string[] = [];
    for (const statement of module.staticExports) {
      for (const entry of statement.entries) {
        if (entry.isType) continue;
        if (entry.exportName.kind === "Default") declared = true;
        if (entry.importName.kind === "All" || entry.importName.kind === "AllButDefault") {
          star = true;
        }
        if (entry.importName.kind === "AllButDefault" && entry.moduleRequest !== null)
          stars.push(entry.moduleRequest.value);
        const exported = named(entry.exportName);
        if (exported === undefined) continue;
        exports.add(exported);
      }
    }
    this.exports = [...exports].sort();
    this.default = declared;
    this.star = star;
    this.stars = stars;
    this.references = references(module, program);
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

const GENERATED_API = /(?:^|\/)_generated\/api(?:\.[cm]?[jt]s)?$/;
/** Keys under which a node holds a type, never a value a reference is spelled in. */
const TYPE_KEYS = new Set([
  "returnType",
  "superTypeArguments",
  "typeAnnotation",
  "typeArguments",
  "typeParameters",
]);
const TYPE_DECLARATIONS = new Set([
  "ImportDeclaration",
  "TSDeclareFunction",
  "TSInterfaceDeclaration",
  "TSTypeAliasDeclaration",
]);

function references(
  { staticExports, staticImports }: ParseResult["module"],
  program: ParseResult["program"],
): string[][] {
  const found: string[][] = [];
  const roots = new Set<string>();
  const named = new Set<string>();
  for (const { entries, moduleRequest } of staticImports) {
    const api = GENERATED_API.test(moduleRequest.value);
    const server = moduleRequest.value === "convex/server";
    for (const { importName, isType, localName } of entries) {
      if (isType) continue;
      if (api && importName.kind === "NamespaceObject") found.push([]);
      if (
        (api && (importName.name === "api" || importName.name === "internal")) ||
        (server && importName.name === "anyApi")
      )
        roots.add(localName.value);
      if (server && importName.name === "makeFunctionReference") named.add(localName.value);
    }
  }
  for (const { entries } of staticExports)
    if (
      entries.some(
        ({ isType, moduleRequest }) => !isType && GENERATED_API.test(moduleRequest?.value ?? ""),
      )
    )
      found.push([]);
  if (roots.size === 0 && named.size === 0) return found;
  const visit = (node: unknown): void => {
    if (Array.isArray(node)) {
      for (const child of node) visit(child);
      return;
    }
    if (typeof node !== "object" || node === null) return;
    const type: unknown = Reflect.get(node, "type");
    if (typeof type === "string" && TYPE_DECLARATIONS.has(type)) return;
    if (type === "Identifier") {
      const name = String(Reflect.get(node, "name"));
      if (roots.has(name) || named.has(name)) found.push([]);
      return;
    }
    if (type === "CallExpression" && named.has(identifier(Reflect.get(node, "callee")) ?? "")) {
      const args: unknown = Reflect.get(node, "arguments");
      const [first, ...rest]: unknown[] = Array.isArray(args) ? args : [];
      const name = literal(first);
      if (name === undefined) {
        found.push([]);
        visit(first);
      } else {
        const at = name.indexOf(":");
        found.push([
          ...(at < 0 ? name : name.slice(0, at)).split("/"),
          at < 0 ? "default" : name.slice(at + 1),
        ]);
      }
      visit(rest);
      return;
    }
    if (type === "MemberExpression") {
      member(node);
      return;
    }
    const keyed =
      (type === "Property" || type === "PropertyDefinition" || type === "MethodDefinition") &&
      Reflect.get(node, "computed") !== true;
    for (const [key, child] of Object.entries(node)) {
      if (TYPE_KEYS.has(key) || (keyed && key === "key")) continue;
      visit(child);
    }
  };
  // A chain read from its root outward: a tracked root's static segments are its path, and the
  // computed segments' own expressions are visited for the references they spell.
  const member = (outer: object): void => {
    const chain: object[] = [];
    let at: unknown = outer;
    while (
      typeof at === "object" &&
      at !== null &&
      Reflect.get(at, "type") === "MemberExpression"
    ) {
      chain.unshift(at);
      at = Reflect.get(at, "object");
    }
    const root =
      typeof at === "object" && at !== null && Reflect.get(at, "type") === "Identifier"
        ? String(Reflect.get(at, "name"))
        : undefined;
    if (root === undefined || !roots.has(root)) visit(at);
    const path: string[] = [];
    let cut = root === undefined || !roots.has(root);
    for (const link of chain) {
      const property: unknown = Reflect.get(link, "property");
      const computed = Reflect.get(link, "computed") === true;
      if (computed) visit(property);
      if (cut) continue;
      const segment = computed ? literal(property) : identifier(property);
      if (segment === undefined) cut = true;
      else path.push(segment);
    }
    if (root !== undefined && roots.has(root)) found.push(path);
  };
  visit(program);
  return found;
}

function identifier(node: unknown): string | undefined {
  if (typeof node !== "object" || node === null) return undefined;
  const name: unknown = Reflect.get(node, "name");
  return typeof name === "string" ? name : undefined;
}

function literal(node: unknown): string | undefined {
  if (typeof node !== "object" || node === null || Reflect.get(node, "type") !== "Literal")
    return undefined;
  const value: unknown = Reflect.get(node, "value");
  return typeof value === "string" ? value : undefined;
}

function named(name: ExportExportName): string | undefined {
  return name.kind === "Name" && name.name !== null ? name.name : undefined;
}
