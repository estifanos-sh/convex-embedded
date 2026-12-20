import path from "node:path";

import { parseSync, type ExportExportName, type ParseResult } from "oxc-parser";
import type { Evaluated, Reached, Spelled } from "../../../../docs/spec/runtime/bundler.yaml";
import type { Bundled } from "../../../../docs/spec/errors/unsupported.yaml";

/** {@link Reached} {@link Spelled} */
export class Lexical {
  /** {@link Evaluated} */
  readonly esm: boolean;
  /** {@link Evaluated} */
  readonly node: boolean;
  /** {@link Reached} */
  readonly imports: ReadonlyArray<{ specifier: string; type: boolean }>;
  /** {@link Reached} */
  readonly exports: readonly string[];
  /** {@link Reached} */
  readonly default: boolean;
  /** {@link Evaluated} */
  readonly star: boolean;
  /** {@link Evaluated} */
  readonly stars: readonly string[];
  /** {@link Spelled} */
  readonly references: ReadonlyArray<readonly string[]>;
  /** {@link Bundled} */
  readonly refused: readonly string[];
  /** {@link Bundled} */
  readonly mutating: readonly string[];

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
    [this.refused, this.mutating] = refused(module, program);
  }

  /** {@link Reached} */
  static decode(source: string, file: string): Lexical | undefined {
    if (path.extname(file) === ".json") return new Lexical(source, parseSync("data.js", ""));
    const parsed = parseSync(file, source);
    return parsed.errors.length === 0 ? new Lexical(source, parsed) : undefined;
  }
}

const GENERATED_API = /(?:^|\/)_generated\/api(?:\.[cm]?[jt]s)?$/;
/** {@link Bundled} */
const SESSION = ["public", "getSession"];
/** {@link Bundled} */
const MUTATIONS = new Set(["mutation", "internalMutation"]);
/** {@link Spelled} */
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
  // docs/spec/runtime/bundler.yaml, Spelled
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

/** {@link Bundled} */
function refused(
  { staticImports }: ParseResult["module"],
  program: ParseResult["program"],
): [string[], string[]] {
  const handles = new Set<string>();
  const logs = new Set<string>();
  const components = new Set<string>();
  for (const { entries, moduleRequest } of staticImports)
    for (const { importName, isType, localName } of entries) {
      if (isType) continue;
      if (moduleRequest.value === "convex/server" && importName.name === "createFunctionHandle")
        handles.add(localName.value);
      if (moduleRequest.value === "convex/server" && importName.name === "log")
        logs.add(localName.value);
      if (GENERATED_API.test(moduleRequest.value) && importName.name === "components")
        components.add(localName.value);
    }
  const found = new Set<string>();
  const mutating = new Set<string>();
  const visit = (node: unknown, inside: boolean): void => {
    if (Array.isArray(node)) {
      for (const child of node) visit(child, inside);
      return;
    }
    if (typeof node !== "object" || node === null) return;
    const type: unknown = Reflect.get(node, "type");
    if (typeof type === "string" && TYPE_DECLARATIONS.has(type)) return;
    const into = inside ? mutating : found;
    if (type === "Identifier" && handles.has(String(Reflect.get(node, "name"))))
      into.add("createFunctionHandle");
    if (type === "MemberExpression" && Reflect.get(node, "computed") !== true) {
      const path = chain(node);
      if (path !== undefined && logs.has(path[0] ?? "") && path[1] === "audit") {
        into.add("log.audit");
        return;
      }
      if (path !== undefined && components.has(path[0] ?? "")) {
        const [, mount, ...rest] = path;
        const answered =
          mount === "embedded" ||
          (mount === "auth" &&
            rest.length === SESSION.length &&
            rest.every((segment, at) => segment === SESSION[at]));
        if (mount !== undefined && !answered) into.add(`components.${mount}`);
        return;
      }
    }
    const builder =
      type === "CallExpression" ? chain(Object(Reflect.get(node, "callee")))?.at(-1) : undefined;
    const within = inside || (builder !== undefined && MUTATIONS.has(builder));
    const keyed =
      (type === "Property" || type === "PropertyDefinition" || type === "MethodDefinition") &&
      Reflect.get(node, "computed") !== true;
    for (const [key, child] of Object.entries(node)) {
      if (TYPE_KEYS.has(key) || (keyed && key === "key")) continue;
      visit(child, within);
    }
  };
  visit(program, false);
  return [[...found].sort(), [...mutating].sort()];
}

/** {@link Bundled} */
function chain(outer: object): string[] | undefined {
  const path: string[] = [];
  let at: unknown = outer;
  while (typeof at === "object" && at !== null && Reflect.get(at, "type") === "MemberExpression") {
    if (Reflect.get(at, "computed") === true) return undefined;
    const property = identifier(Reflect.get(at, "property"));
    if (property === undefined) return undefined;
    path.unshift(property);
    at = Reflect.get(at, "object");
  }
  const root =
    typeof at === "object" && at !== null && Reflect.get(at, "type") === "Identifier"
      ? identifier(at)
      : undefined;
  return root === undefined ? undefined : [root, ...path];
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
