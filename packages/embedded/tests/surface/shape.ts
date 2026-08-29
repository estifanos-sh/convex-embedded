/**
 * The public argument- and return-shape cluster of `AGENTS.md`, written from the specification
 * rather than from the code.
 *
 * @remarks
 * Every assertion here is derived from the law text alone, and the subject is the published
 * declaration surface under `dist/` — the same artifact an application compiles against. Where a
 * test fails, the failure is the deliverable: it is the comparison between the specification and
 * the shipped API that the law registry says nothing has been performing.
 *
 * @internal
 */
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import ts from "typescript";
import { describe, expect, test } from "vitest";

const distRoot = join(dirname(fileURLToPath(import.meta.url)), "../../dist");

/** Every declaration file reachable from one published entrypoint, parsed once. */
function declarationClosure(entry: string): ts.SourceFile[] {
  const pending = [join(distRoot, entry)];
  const visited = new Set<string>();
  const parsed: ts.SourceFile[] = [];

  while (pending.length > 0) {
    const file = pending.pop()!;
    if (!visited.add(file)) continue;
    const source = readFileSync(file, "utf8");
    parsed.push(ts.createSourceFile(file, source, ts.ScriptTarget.ESNext, true));
    for (const match of source.matchAll(/from\s+["']([^"']+)["']/g)) {
      const specifier = match[1]!;
      if (!specifier.startsWith(".")) continue;
      const declaration = resolve(dirname(file), specifier).replace(/\.mjs$/, ".d.mts");
      if (existsSync(declaration)) pending.push(declaration);
    }
  }
  return parsed;
}

const serverClosure = declarationClosure("server.d.mts");

function alias(name: string): ts.TypeNode {
  for (const source of serverClosure) {
    for (const statement of source.statements) {
      if (ts.isTypeAliasDeclaration(statement) && statement.name.text === name)
        return statement.type;
    }
  }
  throw new Error(`no type alias named ${name} on the published server surface`);
}

function text(node: ts.Node): string {
  return node.getSourceFile().text.slice(node.getStart(), node.getEnd());
}

function members(node: ts.TypeNode): ts.TypeNode[] {
  return ts.isUnionTypeNode(node) ? [...node.types] : [node];
}

/** The property names an object type declares, or `undefined` when it declares no properties. */
function properties(node: ts.TypeNode): string[] | undefined {
  if (!ts.isTypeLiteralNode(node)) return undefined;
  const names = node.members.filter(ts.isPropertySignature).map((member) => text(member.name));
  return names.length === node.members.length ? names : undefined;
}

function property(node: ts.TypeNode, name: string): ts.PropertySignature | undefined {
  const parts = ts.isIntersectionTypeNode(node) ? node.types : [node];
  for (const part of parts) {
    if (!ts.isTypeLiteralNode(part)) continue;
    const found = part.members
      .filter(ts.isPropertySignature)
      .find((member) => text(member.name) === name);
    if (found !== undefined) return found;
  }
  return undefined;
}

function declaresNull(node: ts.TypeNode): boolean {
  return members(node).some(
    (member) => ts.isLiteralTypeNode(member) && member.literal.kind === ts.SyntaxKind.NullKeyword,
  );
}

/** Every property name anywhere inside a type, so an argument tree can be searched by spelling. */
function everyPropertyName(node: ts.Node, found: string[] = []): string[] {
  node.forEachChild((child) => {
    if (ts.isPropertySignature(child)) found.push(text(child.name));
    everyPropertyName(child, found);
  });
  return found;
}

/** One component function, addressed by the path an application writes after `components.embedded`. */
interface ComponentOperation {
  readonly path: string;
  readonly verb: string;
  readonly args: ts.TypeNode;
  readonly returns: ts.TypeNode;
}

function componentOperations(): ComponentOperation[] {
  const found: ComponentOperation[] = [];
  const walk = (node: ts.TypeNode, path: string[]): void => {
    if (!ts.isTypeLiteralNode(node)) return;
    for (const member of node.members) {
      if (!ts.isPropertySignature(member) || member.type === undefined) continue;
      const name = text(member.name);
      if (ts.isTypeLiteralNode(member.type)) {
        walk(member.type, [...path, name]);
        continue;
      }
      if (!ts.isTypeReferenceNode(member.type)) continue;
      if (text(member.type.typeName) !== "FunctionReference") continue;
      const [kind, , args, returns] = member.type.typeArguments ?? [];
      if (kind === undefined || args === undefined || returns === undefined) continue;
      found.push({ args, path: [...path, name].join("."), returns, verb: name });
    }
  };
  walk(alias("ComponentApi"), []);
  return found;
}

/**
 * The protocol endpoints an application re-exports from its own Convex module. `DefinedEmbedded`
 * names them as `ReturnType<typeof build*>`, so the builder's declared return type is the
 * published argument shape.
 */
function endpointArguments(): Array<{ path: string; args: ts.TypeNode }> {
  const found: Array<{ path: string; args: ts.TypeNode }> = [];
  for (const source of serverClosure) {
    for (const statement of source.statements) {
      if (!ts.isFunctionDeclaration(statement) || statement.name === undefined) continue;
      const returns = statement.type;
      if (returns === undefined || !ts.isTypeReferenceNode(returns)) continue;
      const registered = text(returns.typeName);
      if (registered !== "RegisteredQuery" && registered !== "RegisteredMutation") continue;
      const args = returns.typeArguments?.[1];
      if (args === undefined) continue;
      found.push({ path: statement.name.text, args });
    }
  }
  return found;
}

/**
 * The CRDT field writers the public replicated mutation builder hands an application on `ctx.db`.
 * `law:noun-loro` names `ctx.db.loro.apply` as public API, so these are public operations on a
 * CRDT field rather than Convex primitives `law:convex-native-vocabulary` exempts.
 */
function crdtFieldWriters(): Array<{ path: string; parameters: ts.ParameterDeclaration[] }> {
  const db = property(alias("EmbeddedMutationCtx"), "db")?.type;
  if (db === undefined || !ts.isIntersectionTypeNode(db)) {
    throw new Error("the public mutation ctx does not intersect a db writer");
  }
  const found: Array<{ path: string; parameters: ts.ParameterDeclaration[] }> = [];
  for (const part of db.types) {
    if (!ts.isTypeReferenceNode(part)) continue;
    let writer: ts.TypeNode;
    try {
      writer = alias(text(part.typeName));
    } catch {
      continue;
    }
    if (!ts.isTypeLiteralNode(writer)) continue;
    for (const namespace of writer.members) {
      if (!ts.isPropertySignature(namespace) || namespace.type === undefined) continue;
      if (!ts.isTypeLiteralNode(namespace.type)) continue;
      for (const method of namespace.type.members) {
        if (!ts.isMethodSignature(method)) continue;
        found.push({
          path: `ctx.db.${text(namespace.name)}.${text(method.name)}`,
          parameters: [...method.parameters],
        });
      }
    }
  }
  return found;
}

const OPERATIONS = componentOperations();
const ENDPOINTS = endpointArguments();
const CRDT_WRITERS = crdtFieldWriters();

function operationAt(path: string): ComponentOperation {
  const found = OPERATIONS.find((operation) => operation.path === path);
  if (found === undefined) throw new Error(`the component surface declares no ${path}`);
  return found;
}

/**
 * `law:storage-nouns` keeps `file`, `mutation`, and `remote` as storage or protocol nouns, and
 * `protocol` is one on its face, so none of them holds a public entity. `crdt` and `rev` are the
 * documented public nouns, and `law:maintenance-vocabulary` names their operations, so an entity
 * law reaches those two namespaces and no others.
 */
const ENTITY_NAMESPACES = ["crdt", "rev"];

function isEntityOperation(operation: ComponentOperation): boolean {
  return ENTITY_NAMESPACES.includes(operation.path.split(".")[0]!);
}

describe("the published surface was read", () => {
  test("the component surface, the protocol endpoints, and the CRDT field writers are all present", () => {
    expect(OPERATIONS.length).toBeGreaterThanOrEqual(25);
    expect(OPERATIONS.map((operation) => operation.path)).toEqual(
      expect.arrayContaining(["crdt.get", "crdt.list", "crdt.remove", "rev.get", "rev.list"]),
    );
    expect(ENDPOINTS.map((endpoint) => endpoint.path)).toEqual(
      expect.arrayContaining(["buildPull", "buildPush", "buildUpload"]),
    );
    expect(CRDT_WRITERS.map((writer) => writer.path)).toEqual([
      "ctx.db.loro.apply",
      "ctx.db.text.splice",
      "ctx.db.count.add",
      "ctx.db.set.add",
      "ctx.db.set.delete",
    ]);
  });
});

describe("one flat argument object", () => {
  test("law:facade-arguments — every component function's argument list is one object", () => {
    const notAnObject = OPERATIONS.filter((operation) => properties(operation.args) === undefined);
    expect(notAnObject.map((operation) => operation.path)).toEqual([]);
  });

  test("law:facade-arguments — a discriminated-union argument is named request and nothing else", () => {
    const enveloped = [
      ...OPERATIONS.map((operation) => ({ args: operation.args, path: operation.path })),
      ...ENDPOINTS,
    ].filter((subject) => {
      const names = properties(subject.args);
      if (names?.length !== 1) return false;
      const only = property(subject.args, names[0]!)?.type;
      return only !== undefined && members(only).every((member) => ts.isTypeLiteralNode(member));
    });
    const misnamed = enveloped.filter((subject) => properties(subject.args)?.[0] !== "request");
    expect(misnamed.map((subject) => subject.path)).toEqual([]);
  });

  // `test.fails` because every CRDT field writer on the public mutation ctx takes its table, row,
  // and field as positional parameters instead of one object. `law:entity-verbs` counts a server
  // facade as public API and `law:convex-native-vocabulary` exempts a closed list of Convex
  // primitives that does not include these, so the positional form is unexempted.
  test.fails("law:facade-arguments — a public facade adds no positional domain arguments", () => {
    const positional = CRDT_WRITERS.filter((writer) => writer.parameters.length > 1);
    expect(
      positional.map(
        (writer) =>
          `${writer.path}(${writer.parameters.map((parameter) => text(parameter.name)).join(", ")})`,
      ),
    ).toEqual([]);
  });
});

describe("identity argument names", () => {
  // `law:maintenance-vocabulary` names the public revision operations. `create` mints the revision
  // and `list` filters under `where`; the other three each address one existing revision, so each
  // is an operation whose authorization and idempotency need the document identity beside it.
  test("law:id-argument-names — a revision operation naming one revision takes the whole tuple", () => {
    for (const path of ["rev.get", "rev.remove", "rev.restore"]) {
      expect([path, properties(operationAt(path).args)]).toEqual([
        path,
        expect.arrayContaining(["revId", "rowId", "table"]),
      ]);
    }
  });

  test("law:id-argument-names — a component CRDT field operation takes { table, rowId, field }", () => {
    const fieldOperations = OPERATIONS.filter(
      (operation) =>
        isEntityOperation(operation) && properties(operation.args)?.includes("field") === true,
    );
    expect(fieldOperations.length).toBeGreaterThanOrEqual(2);
    for (const operation of fieldOperations) {
      expect([operation.path, properties(operation.args)]).toEqual([
        operation.path,
        expect.arrayContaining(["field", "rowId", "table"]),
      ]);
    }
  });

  test("law:id-argument-names — a destructive CRDT transition compares an expected epoch", () => {
    expect(properties(operationAt("crdt.remove").args)).toContain("expectedEpoch");
  });

  // `test.fails` because the CRDT field writers on the public mutation ctx call the row identity
  // `id`, while the component functions for the same field call it `rowId`. The law names one
  // spelling for a CRDT field operation, so the two halves of the surface cannot both be right.
  test.fails("law:id-argument-names — every CRDT field operation names the row identity rowId", () => {
    const identities = CRDT_WRITERS.map((writer) => ({
      names: writer.parameters
        .map((parameter) => text(parameter.name))
        .filter((name) => ["field", "id", "rowId", "table"].includes(name)),
      path: writer.path,
    }));
    expect(
      identities.filter((entry) => !entry.names.includes("rowId")).map((entry) => entry.path),
    ).toEqual([]);
  });
});

describe("list filters and sorting", () => {
  test("law:list-filters — a public list takes its filters under one optional where", () => {
    const lists = OPERATIONS.filter(
      (operation) => operation.verb === "list" && isEntityOperation(operation),
    );
    expect(lists.length).toBeGreaterThanOrEqual(2);
    for (const list of lists) {
      expect([list.path, properties(list.args)?.slice().sort()]).toEqual([
        list.path,
        ["paginationOpts", "where"],
      ]);
      expect(property(list.args, "where")?.questionToken).toBeDefined();
    }
  });

  test("law:list-filters — no argument spells an ordering anything but orderBy or order", () => {
    const forbidden = [
      "asc",
      "ascending",
      "desc",
      "descending",
      "direction",
      "sort",
      "sortBy",
      "sortOrder",
    ];
    const spellings = OPERATIONS.flatMap((operation) =>
      everyPropertyName(operation.args)
        .filter((name) => forbidden.includes(name))
        .map((name) => `${operation.path}.${name}`),
    );
    expect(spellings).toEqual([]);
  });
});

describe("pagination shape", () => {
  /** A read that hands back a continuation cursor is paginating, whatever it names its page. */
  function continuations(operation: ComponentOperation): ts.TypeNode[] {
    return members(operation.returns).filter(
      (member) => property(member, "continueCursor") !== undefined,
    );
  }

  const PAGINATED = OPERATIONS.filter((operation) => continuations(operation).length > 0);

  test("law:pagination-shape — a list declaring paginationOpts returns exactly the page triple", () => {
    const declared = PAGINATED.filter(
      (operation) => properties(operation.args)?.includes("paginationOpts") === true,
    );
    expect(declared.length).toBeGreaterThanOrEqual(5);
    for (const operation of declared) {
      for (const page of continuations(operation)) {
        expect([operation.path, properties(page)?.slice().sort()]).toEqual([
          operation.path,
          ["continueCursor", "isDone", "page"],
        ]);
      }
    }
  });

  // `test.fails` because `protocol.causalRead` and `protocol.checkpointRead` page by hand: each
  // takes a bare `cursor` and resumes from it, so the pagination input is not `paginationOpts`.
  test.fails("law:pagination-shape — every paginated read takes paginationOpts", () => {
    const byHand = PAGINATED.filter(
      (operation) => properties(operation.args)?.includes("paginationOpts") !== true,
    );
    expect(byHand.map((operation) => operation.path)).toEqual([]);
  });

  // `test.fails` for the same two reads on the output side: they return `continueCursor` and
  // `isDone` beside `effects`, `chunks`, and `checkpoint`, so the page is neither named `page` nor
  // the only thing the result carries.
  test.fails("law:pagination-shape — every paginated read returns exactly { page, isDone, continueCursor }", () => {
    const wrong = PAGINATED.filter((operation) =>
      continuations(operation).some((page) => {
        const names = properties(page)?.slice().sort();
        return names?.join(",") !== "continueCursor,isDone,page";
      }),
    );
    expect(wrong.map((operation) => operation.path)).toEqual([]);
  });
});

describe("get and list return shapes", () => {
  test("law:get-list-shape — a single get returns the entity or null", () => {
    const gets = OPERATIONS.filter(
      (operation) => operation.verb === "get" && isEntityOperation(operation),
    );
    expect(gets.length).toBeGreaterThanOrEqual(2);
    for (const get of gets) {
      expect([get.path, declaresNull(get.returns)]).toEqual([get.path, true]);
    }
  });

  test("law:get-list-shape — a list that returns no array paginates", () => {
    const lists = OPERATIONS.filter(
      (operation) => operation.verb === "list" && isEntityOperation(operation),
    );
    expect(lists.length).toBeGreaterThanOrEqual(2);
    for (const list of lists) {
      const array = members(list.returns).some((member) => ts.isArrayTypeNode(member));
      const paginates = members(list.returns).every(
        (member) => property(member, "page") !== undefined,
      );
      expect([list.path, array || paginates]).toEqual([list.path, true]);
    }
  });
});
