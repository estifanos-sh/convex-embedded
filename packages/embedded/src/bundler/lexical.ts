import path from "node:path";

import { parseSync, type ExportExportName, type ParseResult } from "oxc-parser";
import type {
  Evaluated,
  Reached,
  Spelled,
  Stateless,
} from "../../../../docs/spec/runtime/bundler.yaml";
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
  readonly calls: CallGraph;
  /** {@link Stateless} */
  readonly writes: ReadonlyArray<{ name: string; line: number }>;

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
    this.calls = calls(module, program);
    this.writes = writes(module, program, source);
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
export const EVALUATION = "";

/** {@link Bundled} */
export interface CallGraph {
  /** {@link Bundled} */
  uses: ReadonlyMap<string, readonly string[]>;
  /** {@link Bundled} */
  names: ReadonlyMap<string, readonly string[]>;
  /** {@link Bundled} */
  exported: ReadonlyMap<string, string>;
  /** {@link Bundled} */
  imported: ReadonlyMap<string, { specifier: string; name: string }>;
}
/** {@link Stateless} */
const MUTATORS: ReadonlyMap<string, ReadonlySet<string>> = new Map([
  ["Map", new Set(["set", "delete", "clear", "getOrInsert", "getOrInsertComputed"])],
  ["WeakMap", new Set(["set", "delete", "getOrInsert", "getOrInsertComputed"])],
  ["Set", new Set(["add", "delete", "clear"])],
  ["WeakSet", new Set(["add", "delete"])],
  [
    "Array",
    new Set(["push", "pop", "shift", "unshift", "splice", "sort", "reverse", "fill", "copyWithin"]),
  ],
]);
/** {@link Stateless} */
const ITERATORS: ReadonlySet<string> = new Set([
  "every",
  "filter",
  "find",
  "findIndex",
  "flatMap",
  "forEach",
  "from",
  "map",
  "reduce",
  "reduceRight",
  "some",
  "sort",
]);
/** {@link Stateless} */
const FUNCTIONS: ReadonlySet<unknown> = new Set([
  "ArrowFunctionExpression",
  "FunctionDeclaration",
  "FunctionExpression",
]);
/** {@link Stateless} */
const WRAPPERS: ReadonlySet<unknown> = new Set([
  "ParenthesizedExpression",
  "TSAsExpression",
  "TSNonNullExpression",
  "TSSatisfiesExpression",
]);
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
  const visit = (value: unknown): void => {
    for (const node of nodes(value)) enter(node);
  };
  const enter = (node: object): void => {
    const type: unknown = Reflect.get(node, "type");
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
    visit(children(node));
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
function calls(
  { staticExports, staticImports }: ParseResult["module"],
  program: ParseResult["program"],
): CallGraph {
  const handles = new Set<string>();
  const logs = new Set<string>();
  const components = new Set<string>();
  const imported = new Map<string, { specifier: string; name: string }>();
  for (const { entries, moduleRequest } of staticImports)
    for (const { importName, isType, localName } of entries) {
      if (isType) continue;
      imported.set(localName.value, {
        specifier: moduleRequest.value,
        name:
          importName.kind === "NamespaceObject"
            ? "*"
            : importName.kind === "Default"
              ? "default"
              : (importName.name ?? ""),
      });
      if (moduleRequest.value === "convex/server" && importName.name === "createFunctionHandle")
        handles.add(localName.value);
      if (moduleRequest.value === "convex/server" && importName.name === "log")
        logs.add(localName.value);
      if (GENERATED_API.test(moduleRequest.value) && importName.name === "components")
        components.add(localName.value);
    }
  const exported = new Map<string, string>();
  for (const { entries } of staticExports)
    for (const { exportName, importName, isType, localName, moduleRequest } of entries) {
      const name = exportName.kind === "Default" ? "default" : named(exportName);
      if (isType || name === undefined) continue;
      if (moduleRequest === null) {
        exported.set(name, localName.kind === "Name" ? (localName.name ?? name) : "default");
      } else if (importName.kind === "Name" || importName.kind === "All") {
        const binding = `${moduleRequest.value}#${name}`;
        imported.set(binding, {
          specifier: moduleRequest.value,
          name: importName.kind === "All" ? "*" : (importName.name ?? name),
        });
        exported.set(name, binding);
      }
    }
  const declared: Array<[string[], unknown]> = [];
  const evaluated: unknown[] = [];
  for (const statement of program.body) {
    const type: unknown = Reflect.get(statement, "type");
    const declaration: unknown =
      type === "ExportNamedDeclaration" || type === "ExportDefaultDeclaration"
        ? Reflect.get(statement, "declaration")
        : statement;
    if (typeof declaration !== "object" || declaration === null) continue;
    const kind: unknown = Reflect.get(declaration, "type");
    if (typeof kind === "string" && TYPE_DECLARATIONS.has(kind)) continue;
    const id = identifier(Reflect.get(declaration, "id"));
    if (kind === "VariableDeclaration") {
      const declarators: unknown = Reflect.get(declaration, "declarations");
      for (const declarator of Array.isArray(declarators) ? declarators : [])
        declared.push([bound(Reflect.get(Object(declarator), "id")), declarator]);
    } else if (type === "ExportDefaultDeclaration")
      declared.push([id === undefined ? ["default"] : ["default", id], declaration]);
    else if ((kind === "FunctionDeclaration" || kind === "ClassDeclaration") && id !== undefined)
      declared.push([[id], declaration]);
    else evaluated.push(declaration);
  }
  const known = new Set([...imported.keys(), ...declared.flatMap(([names]) => names)]);
  const uses = new Map<string, string[]>();
  const names = new Map<string, string[]>();
  const walk = (bindings: readonly string[], root: unknown): void => {
    const used = new Set<string>();
    const reached = new Set<string>();
    const visit = (value: unknown): void => {
      for (const node of nodes(value)) {
        const name = identifier(node);
        if (Reflect.get(node, "type") === "Identifier" && name !== undefined) {
          if (handles.has(name)) used.add("createFunctionHandle");
          if (known.has(name)) reached.add(name);
          continue;
        }
        const path =
          Reflect.get(node, "type") === "MemberExpression" && Reflect.get(node, "computed") !== true
            ? chain(node)
            : undefined;
        const uses = path === undefined ? undefined : deployed(path, logs, components);
        if (uses !== undefined) {
          for (const use of uses) used.add(use);
          continue;
        }
        visit(path === undefined ? children(node) : Reflect.get(node, "object"));
      }
    };
    visit(root);
    for (const binding of bindings) {
      uses.set(binding, [...(uses.get(binding) ?? []), ...used].sort());
      names.set(binding, [...(names.get(binding) ?? []), ...reached]);
    }
  };
  for (const [bindings, root] of declared) walk(bindings, root);
  walk([EVALUATION], evaluated);
  return { exported, imported, names, uses };
}

/** {@link Stateless} */
function writes(
  { staticImports }: ParseResult["module"],
  program: ParseResult["program"],
  source: string,
): { name: string; line: number }[] {
  const outer = new Map<string, ReadonlySet<string> | undefined>([["globalThis", undefined]]);
  for (const { entries } of staticImports)
    for (const { isType, localName } of entries) if (!isType) outer.set(localName.value, undefined);
  for (const statement of program.body) {
    const declaration: unknown = Reflect.get(statement, "declaration") ?? statement;
    const id = identifier(Reflect.get(Object(declaration), "id"));
    if (id !== undefined) outer.set(id, undefined);
    const declarators: unknown = Reflect.get(Object(declaration), "declarations");
    for (const declarator of nodes(declarators)) {
      const held = bare(Reflect.get(declarator, "init"));
      const type: unknown = Reflect.get(Object(held), "type");
      const made =
        type === "ArrayExpression"
          ? "Array"
          : type === "NewExpression"
            ? identifier(Reflect.get(Object(held), "callee"))
            : undefined;
      for (const name of bound(Reflect.get(declarator, "id")))
        outer.set(name, MUTATORS.get(made ?? ""));
    }
  }
  const found: { name: string; line: number }[] = [];
  const visit = (value: unknown, own: ReadonlySet<string>, called: boolean): void => {
    for (const node of nodes(value)) enter(node, own, called);
  };
  const enter = (node: object, outside: ReadonlySet<string>, called: boolean): void => {
    const type: unknown = Reflect.get(node, "type");
    const names = scoped(node);
    const own = names.length === 0 ? outside : new Set([...outside, ...names]);
    const field = type === "PropertyDefinition" && Reflect.get(node, "static") !== true;
    if (FUNCTIONS.has(type) || (field && !called)) return visit(children(node), own, true);
    if (type === "CallExpression" && !called) {
      const callee = bare(Reflect.get(node, "callee"));
      const property = identifier(Reflect.get(Object(callee), "property"));
      // docs/spec/runtime/bundler.yaml, Stateless
      const now = [
        callee,
        ...(ITERATORS.has(property ?? "") ? nodes(Reflect.get(node, "arguments")) : []),
      ].filter((each) => FUNCTIONS.has(Reflect.get(Object(each), "type")));
      for (const child of nodes(children(node))) {
        const held = bare(child);
        if (now.includes(held)) visit(children(held), new Set([...own, ...scoped(held)]), false);
        else enter(child, own, false);
      }
      return;
    }
    if (called)
      for (const name of written(node, outer))
        if (outer.has(name) && !own.has(name))
          found.push({
            name,
            line: source.slice(0, Number(Reflect.get(node, "start"))).split("\n").length,
          });
    visit(children(node), own, called);
  };
  visit(program, new Set(), false);
  return found;
}

/** {@link Stateless} */
function written(
  node: object,
  outer: ReadonlyMap<string, ReadonlySet<string> | undefined>,
): string[] {
  const type: unknown = Reflect.get(node, "type");
  if (type === "AssignmentExpression") return targets(Reflect.get(node, "left"));
  if (type === "UpdateExpression") return targets(Reflect.get(node, "argument"));
  if (type === "ForOfStatement" || type === "ForInStatement")
    return targets(Reflect.get(node, "left"));
  if (type === "UnaryExpression" && Reflect.get(node, "operator") === "delete")
    return targets(Reflect.get(node, "argument"));
  if (type !== "CallExpression") return [];
  const callee = Object(bare(Reflect.get(node, "callee")));
  const name = identifier(bare(Reflect.get(callee, "object")));
  const method = identifier(Reflect.get(callee, "property"));
  if (name === "Object" && method === "assign")
    return nodes(Reflect.get(node, "arguments")).slice(0, 1).flatMap(rooted);
  return name !== undefined && outer.get(name)?.has(method ?? "") === true ? [name] : [];
}

/** {@link Stateless} */
function targets(pattern: unknown): string[] {
  const target = bare(pattern);
  const type: unknown = Reflect.get(target, "type");
  if (type === "Identifier" || type === "MemberExpression") return rooted(target);
  if (type === "AssignmentPattern") return targets(Reflect.get(target, "left"));
  if (type === "RestElement") return targets(Reflect.get(target, "argument"));
  if (type === "ArrayPattern") return nodes(Reflect.get(target, "elements")).flatMap(targets);
  if (type !== "ObjectPattern") return [];
  return nodes(Reflect.get(target, "properties")).flatMap((property) =>
    targets(Reflect.get(property, "value") ?? property),
  );
}

/** {@link Stateless} */
function rooted(expression: unknown): string[] {
  let at = bare(expression);
  while (Reflect.get(at, "type") === "MemberExpression") at = bare(Reflect.get(at, "object"));
  const name = Reflect.get(at, "type") === "Identifier" ? identifier(at) : undefined;
  return name === undefined ? [] : [name];
}

/** {@link Stateless} */
function bare(expression: unknown): object {
  let at: object = Object(expression);
  while (WRAPPERS.has(Reflect.get(at, "type"))) at = Object(Reflect.get(at, "expression"));
  return at;
}

/** {@link Stateless} */
function scoped(node: object): string[] {
  const type: unknown = Reflect.get(node, "type");
  if (FUNCTIONS.has(type))
    return [
      ...nodes(Reflect.get(node, "params")).flatMap(bound),
      ...bound(Reflect.get(node, "id")),
      ...hoisted(Reflect.get(node, "body")),
    ];
  if (type === "ClassExpression") return bound(Reflect.get(node, "id"));
  if (type === "CatchClause") return bound(Reflect.get(node, "param"));
  if (type === "ForStatement") return declared(Reflect.get(node, "init"));
  if (type === "ForInStatement" || type === "ForOfStatement")
    return declared(Reflect.get(node, "left"));
  if (type === "SwitchStatement")
    return nodes(Reflect.get(node, "cases")).flatMap((each) =>
      declared(Reflect.get(each, "consequent")),
    );
  return type === "BlockStatement" || type === "StaticBlock"
    ? declared(Reflect.get(node, "body"))
    : [];
}

/** {@link Stateless} */
function declared(statements: unknown): string[] {
  return nodes(statements).flatMap((statement) =>
    Reflect.get(statement, "type") === "VariableDeclaration"
      ? nodes(Reflect.get(statement, "declarations")).flatMap((each) =>
          bound(Reflect.get(each, "id")),
        )
      : bound(Reflect.get(statement, "id")),
  );
}

/** {@link Stateless} */
function hoisted(body: unknown): string[] {
  return nodes(body).flatMap((node) => {
    if (FUNCTIONS.has(Reflect.get(node, "type"))) return [];
    const inner = hoisted(children(node));
    return Reflect.get(node, "kind") === "var" ? [...declared(node), ...inner] : inner;
  });
}

/** {@link Bundled} */
function deployed(
  path: readonly string[],
  logs: ReadonlySet<string>,
  components: ReadonlySet<string>,
): readonly string[] | undefined {
  const [root, mount, ...rest] = path;
  if (logs.has(root ?? "") && mount === "audit") return ["log.audit"];
  if (!components.has(root ?? "")) return undefined;
  const answered =
    mount === undefined ||
    mount === "embedded" ||
    (mount === "auth" &&
      rest.length === SESSION.length &&
      rest.every((segment, at) => segment === SESSION[at]));
  return answered ? [] : [`components.${mount}`];
}

/** {@link Spelled} */
function nodes(value: unknown): object[] {
  if (Array.isArray(value)) return value.flatMap(nodes);
  if (typeof value !== "object" || value === null) return [];
  const type: unknown = Reflect.get(value, "type");
  return typeof type === "string" && TYPE_DECLARATIONS.has(type) ? [] : [value];
}

/** {@link Spelled} */
function children(node: object): unknown[] {
  const type: unknown = Reflect.get(node, "type");
  const keyed =
    (type === "Property" || type === "PropertyDefinition" || type === "MethodDefinition") &&
    Reflect.get(node, "computed") !== true;
  return Object.entries(node).flatMap(([key, child]) =>
    TYPE_KEYS.has(key) || (keyed && key === "key") ? [] : [child],
  );
}

/** {@link Bundled} */
function bound(pattern: unknown): string[] {
  if (typeof pattern !== "object" || pattern === null) return [];
  const type: unknown = Reflect.get(pattern, "type");
  if (type === "Identifier") return [String(Reflect.get(pattern, "name"))];
  if (type === "AssignmentPattern") return bound(Reflect.get(pattern, "left"));
  if (type === "RestElement") return bound(Reflect.get(pattern, "argument"));
  if (type === "ArrayPattern") {
    const elements: unknown = Reflect.get(pattern, "elements");
    return (Array.isArray(elements) ? elements : []).flatMap(bound);
  }
  if (type === "ObjectPattern") {
    const properties: unknown = Reflect.get(pattern, "properties");
    return (Array.isArray(properties) ? properties : []).flatMap((property: unknown) =>
      Reflect.get(Object(property), "type") === "RestElement"
        ? bound(property)
        : bound(Reflect.get(Object(property), "value")),
    );
  }
  return [];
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
