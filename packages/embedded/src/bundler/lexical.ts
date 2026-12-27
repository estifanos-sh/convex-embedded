import path from "node:path";

import {
  parseSync,
  Visitor,
  type ArrowFunctionExpression,
  type ExportExportName,
  type ForInStatement,
  type ForOfStatement,
  type Function as FunctionNode,
  type MemberExpression,
  type Node,
  type ParseResult,
  type PrivateFieldExpression,
  type Program,
  type Statement,
  type StaticMemberExpression,
  type VisitorObject,
} from "oxc-parser";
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
const WRAPPERS: ReadonlySet<string> = new Set([
  "ParenthesizedExpression",
  "TSAsExpression",
  "TSNonNullExpression",
  "TSSatisfiesExpression",
]);
/** {@link Spelled} */
const TYPED = [
  "ImportDeclaration",
  "TSClassImplements",
  "TSConditionalType",
  "TSConstructorType",
  "TSDeclareFunction",
  "TSFunctionType",
  "TSImportType",
  "TSInterfaceDeclaration",
  "TSMappedType",
  "TSNamedTupleMember",
  "TSTypeAliasDeclaration",
  "TSTypeAnnotation",
  "TSTypeLiteral",
  "TSTypeParameterDeclaration",
  "TSTypeParameterInstantiation",
  "TSTypeQuery",
  "TSTypeReference",
] as const;
const TYPE_DECLARATIONS: ReadonlySet<string> = new Set([
  "ImportDeclaration",
  "TSDeclareFunction",
  "TSInterfaceDeclaration",
  "TSTypeAliasDeclaration",
]);

/** {@link Spelled} */
function values(
  program: Program,
  read: Set<object>,
  named: (name: string) => void,
  member: (node: MemberExpression) => void,
  handlers: VisitorObject = {},
): void {
  const typed = { end: 0 };
  const skip = (node: { end: number }): void => {
    typed.end = Math.max(typed.end, node.end);
  };
  const keyed = (node: { computed: boolean; key: object }): void => {
    if (!node.computed) read.add(node.key);
  };
  new Visitor({
    ...Object.fromEntries(TYPED.map((type) => [type, skip])),
    Property: keyed,
    PropertyDefinition: keyed,
    MethodDefinition: keyed,
    Identifier(node) {
      if (node.start >= typed.end && !read.has(node)) named(node.name);
    },
    MemberExpression(node) {
      if (node.start >= typed.end) member(node);
    },
    ...handlers,
  }).visit(program);
}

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
  const read = new Set<object>();
  const bare = (name: string): void => {
    if (roots.has(name) || named.has(name)) found.push([]);
  };
  // docs/spec/runtime/bundler.yaml, Spelled
  const member = (node: MemberExpression): void => {
    if (!node.computed) read.add(node.property);
    if (read.has(node)) return;
    const segments: Array<string | undefined> = [];
    let at: Node = node;
    for (; at.type === "MemberExpression"; at = at.object) {
      read.add(at);
      segments.unshift(at.computed ? literal(at.property) : at.property.name);
    }
    if (at.type !== "Identifier" || !roots.has(at.name)) return;
    read.add(at);
    const cut = segments.indexOf(undefined);
    found.push(segments.slice(0, cut < 0 ? segments.length : cut).map(String));
  };
  values(program, read, bare, member, {
    CallExpression({ callee, arguments: [first] }) {
      if (callee.type !== "Identifier" || !named.has(callee.name)) return;
      read.add(callee);
      const name = literal(first);
      if (name === undefined) {
        found.push([]);
        return;
      }
      const at = name.indexOf(":");
      found.push([
        ...(at < 0 ? name : name.slice(0, at)).split("/"),
        at < 0 ? "default" : name.slice(at + 1),
      ]);
    },
  });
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
  const declared: Array<[string[], Statement]> = [];
  const evaluated: Statement[] = [];
  for (const statement of program.body) {
    const declaration =
      statement.type === "ExportNamedDeclaration" || statement.type === "ExportDefaultDeclaration"
        ? statement.declaration
        : statement;
    if (declaration === null || TYPE_DECLARATIONS.has(declaration.type)) continue;
    const id = "id" in declaration ? identifier(declaration.id) : undefined;
    if (declaration.type === "VariableDeclaration") {
      for (const declarator of declaration.declarations)
        declared.push([bound(declarator.id), { ...declaration, declarations: [declarator] }]);
    } else if (statement.type === "ExportDefaultDeclaration")
      declared.push([id === undefined ? ["default"] : ["default", id], statement]);
    else if (
      (declaration.type === "FunctionDeclaration" || declaration.type === "ClassDeclaration") &&
      id !== undefined
    )
      declared.push([[id], statement]);
    else evaluated.push(statement);
  }
  const known = new Set([...imported.keys(), ...declared.flatMap(([names]) => names)]);
  const uses = new Map<string, string[]>();
  const names = new Map<string, string[]>();
  const walk = (bindings: readonly string[], body: Statement[]): void => {
    const used = new Set<string>();
    const reached = new Set<string>();
    const read = new Set<object>();
    const reach = (name: string): void => {
      if (handles.has(name)) used.add("createFunctionHandle");
      if (known.has(name)) reached.add(name);
    };
    const member = (node: MemberExpression): void => {
      if (read.has(node)) return;
      const links: Array<StaticMemberExpression | PrivateFieldExpression> = [];
      let at: Node = node;
      for (; at.type === "MemberExpression" && !at.computed; at = at.object) links.push(at);
      const [outermost] = links;
      if (at.type !== "Identifier" || outermost === undefined) return;
      read.add(outermost.property);
      const path = [at, ...links.reverse().map((link) => link.property)].map(({ name }) => name);
      const answered = deployed(path, logs, components);
      if (answered === undefined) return;
      for (const use of answered) used.add(use);
      for (const link of links) read.add(link).add(link.property);
      read.add(at);
    };
    values({ ...program, body }, read, reach, member);
    for (const binding of bindings) {
      uses.set(binding, [...(uses.get(binding) ?? []), ...used].sort());
      names.set(binding, [...(names.get(binding) ?? []), ...reached]);
    }
  };
  for (const [bindings, statement] of declared) walk(bindings, [statement]);
  walk([EVALUATION], evaluated);
  return { exported, imported, names, uses };
}

/** {@link Stateless} */
function writes(
  { staticImports }: ParseResult["module"],
  program: Program,
  source: string,
): { name: string; line: number }[] {
  const outer = new Map<string, ReadonlySet<string> | undefined>([["globalThis", undefined]]);
  for (const { entries } of staticImports)
    for (const { isType, localName } of entries) if (!isType) outer.set(localName.value, undefined);
  for (const statement of program.body) {
    const declaration =
      "declaration" in statement ? (statement.declaration ?? statement) : statement;
    const id = "id" in declaration ? identifier(declaration.id) : undefined;
    if (id !== undefined) outer.set(id, undefined);
    if (declaration.type !== "VariableDeclaration") continue;
    for (const declarator of declaration.declarations) {
      const held = declarator.init === null ? undefined : bare(declarator.init);
      const made =
        held?.type === "ArrayExpression"
          ? "Array"
          : held?.type === "NewExpression"
            ? identifier(held.callee)
            : undefined;
      for (const name of bound(declarator.id)) outer.set(name, MUTATORS.get(made ?? ""));
    }
  }
  const found: { name: string; line: number; scopes: ReadonlySet<string>[] }[] = [];
  const scopes: Set<string>[] = [];
  const hoisting: Set<string>[] = [];
  const called: boolean[] = [false];
  const now = new Set<object>();
  const open = (names: readonly string[]): Set<string> => {
    const scope = new Set(names);
    scopes.push(scope);
    return scope;
  };
  const close = (): void => {
    scopes.pop();
  };
  const enter = (node: FunctionNode | ArrowFunctionExpression): void => {
    called.push(called.at(-1) === true || !now.has(node));
    hoisting.push(open([...node.params.flatMap(bound), ...bound("id" in node ? node.id : null)]));
  };
  const unhoist = (): void => {
    hoisting.pop();
    close();
  };
  const leave = (): void => {
    called.pop();
    unhoist();
  };
  // docs/spec/runtime/bundler.yaml, Stateless
  const write = (node: Node, names: readonly string[]): void => {
    if (called.at(-1) !== true) return;
    for (const name of names)
      if (outer.has(name))
        found.push({
          name,
          line: source.slice(0, node.start).split("\n").length,
          scopes: [...scopes],
        });
  };
  const looped = (node: ForInStatement | ForOfStatement): void => {
    open(declared([node.left]));
    write(node, bound(node.left));
  };
  new Visitor({
    FunctionDeclaration: enter,
    "FunctionDeclaration:exit": leave,
    FunctionExpression: enter,
    "FunctionExpression:exit": leave,
    ArrowFunctionExpression: enter,
    "ArrowFunctionExpression:exit": leave,
    PropertyDefinition(node) {
      called.push(called.at(-1) === true || !node.static);
    },
    "PropertyDefinition:exit": () => void called.pop(),
    ClassExpression: (node) => void open(bound(node.id)),
    "ClassExpression:exit": close,
    CatchClause: (node) => void open(bound(node.param)),
    "CatchClause:exit": close,
    ForStatement: (node) => void open(declared([node.init])),
    "ForStatement:exit": close,
    ForInStatement: looped,
    "ForInStatement:exit": close,
    ForOfStatement: looped,
    "ForOfStatement:exit": close,
    SwitchStatement: (node) => void open(node.cases.flatMap((each) => declared(each.consequent))),
    "SwitchStatement:exit": close,
    BlockStatement: (node) => void open(declared(node.body)),
    "BlockStatement:exit": close,
    StaticBlock: (node) => void hoisting.push(open(declared(node.body))),
    "StaticBlock:exit": unhoist,
    VariableDeclaration(node) {
      if (node.kind !== "var") return;
      for (const name of declared([node])) hoisting.at(-1)?.add(name);
    },
    AssignmentExpression: (node) => write(node, bound(node.left)),
    UpdateExpression: (node) => write(node, bound(node.argument)),
    UnaryExpression(node) {
      if (node.operator === "delete") write(node, bound(node.argument));
    },
    CallExpression(node) {
      const callee = bare(node.callee);
      const member = callee.type === "MemberExpression" && !callee.computed ? callee : undefined;
      const method = member?.property.name ?? "";
      if (called.at(-1) !== true) {
        now.add(callee);
        if (ITERATORS.has(method)) for (const each of node.arguments) now.add(bare(each));
        return;
      }
      const name = member === undefined ? undefined : identifier(bare(member.object));
      if (name === "Object" && method === "assign")
        write(node, node.arguments.slice(0, 1).flatMap(rooted));
      else if (outer.get(name ?? "")?.has(method) === true) write(node, [String(name)]);
    },
  }).visit(program);
  return found.flatMap(({ name, line, scopes }) =>
    scopes.some((scope) => scope.has(name)) ? [] : [{ name, line }],
  );
}

/** {@link Stateless} */
function rooted(expression: Node): string[] {
  let at = bare(expression);
  while (at.type === "MemberExpression") at = bare(at.object);
  return at.type === "Identifier" ? [at.name] : [];
}

/** {@link Stateless} */
function bare(expression: Node): Node {
  let at = expression;
  while ("expression" in at && typeof at.expression === "object" && WRAPPERS.has(at.type))
    at = at.expression;
  return at;
}

/** {@link Stateless} */
function declared(statements: ReadonlyArray<Node | null>): string[] {
  return statements.flatMap((statement) => {
    if (statement !== null && TYPE_DECLARATIONS.has(statement.type)) return [];
    if (statement?.type === "VariableDeclaration")
      return statement.declarations.flatMap((each) => bound(each.id));
    return statement !== null && "id" in statement ? bound(statement.id) : [];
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

/** {@link Bundled} {@link Stateless} */
function bound(pattern: Node | null): string[] {
  const target = pattern && bare(pattern);
  switch (target?.type) {
    case "Identifier":
      return [target.name];
    case "MemberExpression":
      return rooted(target);
    case "AssignmentPattern":
      return bound(target.left);
    case "RestElement":
      return bound(target.argument);
    case "ArrayPattern":
      return target.elements.flatMap(bound);
    case "ObjectPattern":
      return target.properties.flatMap((property) =>
        bound(property.type === "RestElement" ? property : property.value),
      );
    default:
      return [];
  }
}

function identifier(node: Node | null): string | undefined {
  return node?.type === "Identifier" ? node.name : undefined;
}

function literal(node: Node | undefined): string | undefined {
  return node?.type === "Literal" && typeof node.value === "string" ? node.value : undefined;
}

function named(name: ExportExportName): string | undefined {
  return name.kind === "Name" && name.name !== null ? name.name : undefined;
}
