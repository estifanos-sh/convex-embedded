import { declarationClosure } from "../testkit/declarations";

import ts from "typescript";
import { describe, expect, test } from "vitest";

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
 * The protocol endpoints an application re-exports from its own Convex module: the registered
 * function each endpoint class declares, whose declared type is the published argument shape.
 */
function endpointArguments(): Array<{ path: string; args: ts.TypeNode }> {
  const found: Array<{ path: string; args: ts.TypeNode }> = [];
  for (const source of serverClosure) {
    for (const statement of source.statements) {
      if (!ts.isClassDeclaration(statement) || statement.name === undefined) continue;
      for (const member of statement.members) {
        if (!ts.isPropertyDeclaration(member) || member.type === undefined) continue;
        if (!ts.isTypeReferenceNode(member.type)) continue;
        const registered = text(member.type.typeName);
        if (registered !== "RegisteredQuery" && registered !== "RegisteredMutation") continue;
        const args = member.type.typeArguments?.[1];
        if (args === undefined) continue;
        found.push({ path: `${statement.name.text}.${text(member.name)}`, args });
      }
    }
  }
  return found;
}

/**
 * The merge field writers the public replicated mutation builder hands an application on `ctx.db`.
 * the rule names `ctx.db.field.merge` as public API, so these are public operations on a
 * merge field rather than Convex primitives the rule exempts.
 */
function mergeFieldWriters(): Array<{ path: string; parameters: ts.ParameterDeclaration[] }> {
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
const MERGE_WRITERS = mergeFieldWriters();

function operationAt(path: string): ComponentOperation {
  const found = OPERATIONS.find((operation) => operation.path === path);
  if (found === undefined) throw new Error(`the component surface declares no ${path}`);
  return found;
}

/**
 * the rule keeps `file`, `mutation`, and `remote` as storage or protocol nouns, and
 * `protocol` is one on its face, so none of them holds a public entity. `merge` and `rev` are the
 * documented public nouns, and the rule names their operations, so an entity
 * law reaches those two namespaces and no others.
 */
const ENTITY_NAMESPACES = ["merge", "rev"];

function isEntityOperation(operation: ComponentOperation): boolean {
  return ENTITY_NAMESPACES.includes(operation.path.split(".")[0]!);
}

describe("the published surface was read", () => {
  test("the component surface, the protocol endpoints, and the merge field writers are all present", () => {
    expect(OPERATIONS.map((operation) => operation.path)).toEqual(
      expect.arrayContaining(["merge.get", "merge.list", "merge.remove", "rev.get", "rev.list"]),
    );
    expect(ENDPOINTS.map((endpoint) => endpoint.path)).toEqual(
      expect.arrayContaining(["Pull.query", "Push.mutation", "Upload.mutation"]),
    );
    expect(MERGE_WRITERS.map((writer) => writer.path)).toEqual([
      "ctx.db.field.merge",
      "ctx.db.text.splice",
      "ctx.db.count.add",
      "ctx.db.set.add",
      "ctx.db.set.delete",
    ]);
  });

  test("does not retain the retired document-specific opaque apply path", () => {
    expect(MERGE_WRITERS.map((writer) => writer.path)).not.toContain("ctx.db.doc.apply");
  });
});

describe("one flat argument object", () => {
  test("every component function's argument list is one object", () => {
    const notAnObject = OPERATIONS.filter((operation) => properties(operation.args) === undefined);
    expect(notAnObject.map((operation) => operation.path)).toEqual([]);
  });
});

describe("identity argument names", () => {
  test("a revision operation naming one revision takes the whole tuple", () => {
    for (const path of ["rev.get", "rev.remove", "rev.restore"]) {
      expect([path, properties(operationAt(path).args)]).toEqual([
        path,
        expect.arrayContaining(["revId", "rowId", "table"]),
      ]);
    }
  });

  test("a component merge field operation takes { table, rowId, field }", () => {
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

  test("a destructive merge transition compares an expected epoch", () => {
    expect(properties(operationAt("merge.remove").args)).toContain("expectedEpoch");
  });
});

describe("list filters and sorting", () => {
  test("a public list takes its filters under one optional where", () => {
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
});

describe("pagination shape", () => {
  /** A read that hands back a continuation cursor is paginating, whatever it names its page. */
  function continuations(operation: ComponentOperation): ts.TypeNode[] {
    return members(operation.returns).filter(
      (member) => property(member, "continueCursor") !== undefined,
    );
  }

  const PAGINATED = OPERATIONS.filter((operation) => continuations(operation).length > 0);

  test("a list declaring paginationOpts returns exactly the page triple", () => {
    const declared = PAGINATED.filter(
      (operation) => properties(operation.args)?.includes("paginationOpts") === true,
    );
    expect(declared.length).toBeGreaterThanOrEqual(4);
    for (const operation of declared) {
      for (const page of continuations(operation)) {
        expect([operation.path, properties(page)?.slice().sort()]).toEqual([
          operation.path,
          ["continueCursor", "isDone", "page"],
        ]);
      }
    }
  });
});

describe("get and list return shapes", () => {
  test("a single get returns the entity or null", () => {
    const gets = OPERATIONS.filter(
      (operation) => operation.verb === "get" && isEntityOperation(operation),
    );
    expect(gets.length).toBeGreaterThanOrEqual(2);
    for (const get of gets) {
      expect([get.path, declaresNull(get.returns)]).toEqual([get.path, true]);
    }
  });

  test("a list that returns no array paginates", () => {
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
