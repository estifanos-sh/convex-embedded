/**
 * The naming and vocabulary cluster of `AGENTS.md`, written from the specification rather than from
 * the code.
 *
 * @remarks
 * Every assertion here is derived from the law text alone, and the subject is the published
 * declaration surface under `dist/` — the vocabulary an application actually types. These laws are
 * statements about spelling, so a static comparison against the shipped declarations refuses every
 * violation the declarations can carry, which is stronger than any behavioural probe of the same
 * claim. Where a test fails, the failure is the deliverable: it is the comparison between the
 * specification and the shipped names that the law registry says nothing has been performing.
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
const browserClosure = declarationClosure("browser.d.mts");
const valuesClosure = declarationClosure("values.d.mts");

function text(node: ts.Node): string {
  return node.getSourceFile().text.slice(node.getStart(), node.getEnd());
}

function alias(closure: ts.SourceFile[], name: string): ts.TypeNode {
  for (const source of closure) {
    for (const statement of source.statements) {
      if (ts.isTypeAliasDeclaration(statement) && statement.name.text === name)
        return statement.type;
    }
  }
  throw new Error(`no type alias named ${name} on the published surface`);
}

/** The declared type of a published `declare const`. */
function constant(closure: ts.SourceFile[], name: string): ts.TypeNode {
  for (const source of closure) {
    for (const statement of source.statements) {
      if (!ts.isVariableStatement(statement)) continue;
      for (const declared of statement.declarationList.declarations) {
        if (ts.isIdentifier(declared.name) && declared.name.text === name && declared.type)
          return declared.type;
      }
    }
  }
  throw new Error(`no constant named ${name} on the published surface`);
}

/** The interface, object alias, class, or function a published declaration file names. */
function declaration(closure: ts.SourceFile[], name: string): ts.Node {
  for (const source of closure) {
    for (const statement of source.statements) {
      const declared = (statement as { name?: ts.Node }).name;
      if (declared !== undefined && ts.isIdentifier(declared) && declared.text === name)
        return statement;
    }
  }
  throw new Error(`no declaration named ${name} on the published surface`);
}

/** The members a named interface or object type alias declares, so both spell one surface. */
function memberList(closure: ts.SourceFile[], name: string): readonly ts.TypeElement[] | undefined {
  for (const source of closure) {
    for (const statement of source.statements) {
      if (ts.isInterfaceDeclaration(statement) && statement.name.text === name)
        return statement.members;
      if (
        ts.isTypeAliasDeclaration(statement) &&
        statement.name.text === name &&
        ts.isTypeLiteralNode(statement.type)
      )
        return statement.type.members;
    }
  }
  return undefined;
}

function members(node: ts.TypeNode): ts.TypeNode[] {
  return ts.isUnionTypeNode(node) ? [...node.types] : [node];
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

/** Every member name anywhere inside a declaration, so a type tree can be searched by spelling. */
function everyMemberName(node: ts.Node, found: string[] = []): string[] {
  node.forEachChild((child) => {
    if (ts.isPropertySignature(child) || ts.isMethodSignature(child)) found.push(text(child.name));
    everyMemberName(child, found);
  });
  return found;
}

const last = (path: string): string => path.split(".").at(-1)!;

/** The words a camelCase identifier spells, lowercased, so a compound name can be inspected. */
function words(name: string): string[] {
  return name.split(/(?=[A-Z])/).map((word) => word.toLowerCase());
}

/** One public namespace tree: the operations it publishes and the namespaces that address them. */
interface Surface {
  readonly namespaces: string[];
  readonly operations: string[];
}

/** The component functions an application addresses after `components.embedded`. */
function componentSurface(): Surface {
  const namespaces: string[] = [];
  const operations: string[] = [];
  const walk = (node: ts.TypeNode, path: string[]): void => {
    if (!ts.isTypeLiteralNode(node)) return;
    for (const member of node.members) {
      if (!ts.isPropertySignature(member) || member.type === undefined) continue;
      const name = text(member.name);
      if (ts.isTypeLiteralNode(member.type)) {
        namespaces.push([...path, name].join("."));
        walk(member.type, [...path, name]);
        continue;
      }
      if (!ts.isTypeReferenceNode(member.type)) continue;
      if (text(member.type.typeName) === "FunctionReference")
        operations.push([...path, name].join("."));
    }
  };
  walk(alias(serverClosure, "ComponentApi"), []);
  return { namespaces, operations };
}

/**
 * The CRDT field namespaces the public replicated mutation builder hands an application on
 * `ctx.db`. `law:doc-field` names `ctx.db.doc.apply` as public API, so these are public operations
 * on a CRDT field rather than the Convex primitives `law:convex-native-vocabulary` exempts.
 */
function crdtWriterSurface(): Surface {
  const writer = alias(serverClosure, "CrdtIntentWriter");
  const namespaces: string[] = [];
  const operations: string[] = [];
  if (!ts.isTypeLiteralNode(writer))
    throw new Error("the CRDT intent writer declares no namespaces");
  for (const namespace of writer.members) {
    if (!ts.isPropertySignature(namespace) || namespace.type === undefined) continue;
    if (!ts.isTypeLiteralNode(namespace.type)) continue;
    const path = `ctx.db.${text(namespace.name)}`;
    namespaces.push(path);
    for (const method of namespace.type.members) {
      if (ts.isMethodSignature(method)) operations.push(`${path}.${text(method.name)}`);
    }
  }
  return { namespaces, operations };
}

/**
 * Every method the published declarations reach through the two TypeScript storage roots.
 * `RuntimeStorage` is the contract the execution layer holds and `StorageBackend` adds the
 * lifecycle, so between them they are the TypeScript half of the boundary `law:storage-verbs`
 * governs.
 */
function storageMethods(): string[] {
  const found = new Set<string>();
  const walk = (
    declared: readonly ts.TypeElement[],
    path: string[],
    chain: readonly string[],
  ): void => {
    for (const member of declared) {
      if (ts.isMethodSignature(member)) {
        found.add([...path, text(member.name)].join("."));
        continue;
      }
      if (!ts.isPropertySignature(member) || member.type === undefined) continue;
      const name = text(member.name);
      if (ts.isTypeLiteralNode(member.type)) {
        walk(member.type.members, [...path, name], chain);
        continue;
      }
      if (!ts.isTypeReferenceNode(member.type)) continue;
      const reference = text(member.type.typeName);
      if (chain.includes(reference)) continue;
      const nested = memberList(serverClosure, reference);
      if (nested !== undefined) walk(nested, [...path, name], [...chain, reference]);
    }
  };
  for (const root of ["RuntimeStorage", "StorageBackend"]) {
    const declared = memberList(serverClosure, root);
    if (declared === undefined) throw new Error(`no storage root named ${root} is published`);
    walk(declared, ["storage"], [root]);
  }
  return [...found].sort();
}

const COMPONENT = componentSurface();
const CRDT_WRITERS = crdtWriterSurface();
const STORAGE_METHODS = storageMethods();

/** Every namespace and operation the lexicon's public grammar reaches, in one address space. */
const PUBLIC_NAMESPACES = [...COMPONENT.namespaces, ...CRDT_WRITERS.namespaces];
const PUBLIC_OPERATIONS = [...COMPONENT.operations, ...CRDT_WRITERS.operations];

/**
 * `law:storage-nouns` keeps `file`, `mutation`, and `remote` as storage or protocol nouns, and
 * `protocol` is one on its face, so none of them holds a public entity. `crdt` and `rev` are the
 * documented public nouns, and `law:maintenance-vocabulary` names their operations, so an entity
 * law reaches those two namespaces and no others.
 */
const ENTITY_NAMESPACES = ["crdt", "rev"];

const ENTITY_OPERATIONS = COMPONENT.operations.filter((path) =>
  ENTITY_NAMESPACES.includes(path.split(".")[0]!),
);

/** The verb table of `law:entity-verbs` plus the one domain verb `law:domain-verbs` registers. */
const ENTITY_VERBS = ["get", "list", "create", "update", "upsert", "remove"];
const REGISTERED_DOMAIN_VERBS = ["restore"];

/** The spellings the entity table's "do not use" column retires for a read. */
const READ_SYNONYMS = ["read", "fetch", "find", "lookup", "scan", "query", "all", "getAll"];

const MAINTENANCE_VOCABULARY = [
  "crdt.get",
  "crdt.list",
  "crdt.remove",
  "rev.create",
  "rev.get",
  "rev.list",
  "rev.restore",
  "rev.remove",
];

/** The storage verb table, plus the roots and job transitions `law:bare-verbs` exempts. */
const STORAGE_VERBS = ["read", "write", "delete", "clear", "encode", "decode", "push", "pull"];
const BARE_STORAGE_VERBS = ["open", "setup", "commit", "close", "complete", "fail", "cancel"];

/** The spellings the storage table's "absorbs — do not use" column retires. */
const ABSORBED_STORAGE_VERBS = [
  "ack",
  "apply",
  "check",
  "claim",
  "count",
  "deleteAll",
  "drop",
  "due",
  "fetch",
  "find",
  "gather",
  "get",
  "import",
  "insert",
  "list",
  "lookup",
  "patch",
  "persist",
  "project",
  "prune",
  "put",
  "release",
  "renew",
  "replace",
  "replicate",
  "scan",
  "serialize",
  "deserialize",
  "set",
  "settle",
  "should",
  "stage",
  "store",
  "sync",
  "truncate",
];

/** Nouns `AGENTS.md` registers with a `dedicated noun` clause; a namespace naming one is not mere file organization. */
const REGISTERED_NOUNS = ["crdt", "doc", "loro", "rev", "storage"];

describe("the published vocabulary was read", () => {
  test("the component namespaces, the CRDT field writers, and the storage roots are all present", () => {
    expect(COMPONENT.namespaces).toEqual(
      expect.arrayContaining(["crdt", "protocol", "rev", "remote.client"]),
    );
    expect(COMPONENT.operations.length).toBeGreaterThanOrEqual(25);
    expect(CRDT_WRITERS.namespaces).toEqual([
      "ctx.db.doc",
      "ctx.db.text",
      "ctx.db.count",
      "ctx.db.set",
    ]);
    expect(STORAGE_METHODS.length).toBeGreaterThanOrEqual(30);
  });

  test("the CRDT field namespaces reach an application through the public mutation ctx", () => {
    const db = property(alias(serverClosure, "EmbeddedMutationCtx"), "db")?.type;
    expect(db).toBeDefined();
    const intersected = ts.isIntersectionTypeNode(db!) ? db.types.map((part) => text(part)) : [];
    expect(intersected).toContain("CrdtIntentWriter");
  });
});

describe("public entity verbs", () => {
  test("law:entity-verbs — each public entity namespace reads one entity as get and many as list", () => {
    for (const namespace of ENTITY_NAMESPACES) {
      const verbs = ENTITY_OPERATIONS.filter((path) => path.startsWith(`${namespace}.`)).map(last);
      expect([namespace, verbs.includes("get"), verbs.includes("list")]).toEqual([
        namespace,
        true,
        true,
      ]);
      expect([namespace, verbs.filter((verb) => READ_SYNONYMS.includes(verb))]).toEqual([
        namespace,
        [],
      ]);
    }
  });

  test("law:entity-verbs — no public entity operation names a create with a retired synonym", () => {
    const retired = ["insert", "add", "make", "save", "set", "write", "patch", "modify"];
    const violations = ENTITY_OPERATIONS.filter((path) => retired.includes(words(last(path))[0]!));
    expect(violations).toEqual([]);
  });

  // `test.fails` because `rev` publishes two operations whose verbs are in neither the entity table
  // nor the domain-verb registry: `createReplay` and `retain`. Both are driver-plane: only
  // `src/server/define.ts` and `src/runtime/runner.ts` call them, no application, test, demo, or
  // doc does, and the documented `rev` surface is exactly the canonical five. Neither can become
  // `internalMutation`, because a component's internal functions are absent from its `ComponentApi`
  // — `rev.createLocal`, `rev.retainLocal`, and `rev.restoreRead` are — and the hosted driver
  // substitutes both for the app's own reference from the app's address space. The violation is
  // placement, not visibility.
  test.fails("law:entity-verbs — a public entity operation uses an approved or registered verb", () => {
    const approved = [...ENTITY_VERBS, ...REGISTERED_DOMAIN_VERBS];
    const unapproved = ENTITY_OPERATIONS.filter((path) => !approved.includes(last(path)));
    expect(unapproved).toEqual([]);
  });
});

describe("storage-shaped verbs", () => {
  test("law:storage-verbs — no storage method uses a spelling the table absorbs", () => {
    const absorbed = STORAGE_METHODS.filter((path) =>
      words(last(path)).some((word) => ABSORBED_STORAGE_VERBS.includes(word)),
    );
    expect(absorbed).toEqual([]);
  });

  test("law:storage-verbs — the remote wire transfer is spelled push and pull", () => {
    const wire = STORAGE_METHODS.filter((path) => ["push", "pull"].includes(last(path)));
    expect(wire.length).toBeGreaterThanOrEqual(2);
  });

  // `test.fails` because seven published storage methods are spelled with something that is neither
  // a table verb nor a bare root verb: `remote.start` where the root verb is `open`,
  // `remote.identity`, `commitOneDocWrite`, and the four `*DebugRead` roots, which carry the
  // flattened form `law:ffi-flattening` reserves for the binding layer. `remote.identity` is a
  // missing verb, not a second spelling of `identity.read`: it refreshes auth, queries the
  // deployment for the identity and wire contract it accepts, and writes that answer into the
  // store, which is what the local `identity.read` then returns.
  test.fails("law:storage-verbs — every storage method is spelled with an approved verb", () => {
    const approved = [...STORAGE_VERBS, ...BARE_STORAGE_VERBS];
    const unapproved = STORAGE_METHODS.filter((path) => {
      const verb = last(path);
      return !approved.includes(verb) && !/^(is|has)[A-Z]/.test(verb);
    });
    expect(unapproved).toEqual([]);
  });
});

describe("public namespace grammar", () => {
  test("law:namespace-grammar — every public namespace segment is one singular lowercase noun", () => {
    const segments = [...new Set(PUBLIC_NAMESPACES.flatMap((path) => path.split(".")))].filter(
      (segment) => !["ctx", "db"].includes(segment),
    );
    expect(segments.filter((segment) => !/^[a-z]+$/.test(segment))).toEqual([]);
    expect(segments.filter((segment) => segment.endsWith("s"))).toEqual([]);
  });

  test("law:namespace-grammar — no public operation nests past noun.noun.verb", () => {
    const deep = COMPONENT.operations.filter((path) => path.split(".").length > 3);
    expect(deep).toEqual([]);
  });

  // `test.fails` because seven component functions spell their leaf as a verb-plus-noun compound —
  // `protocol.causalRead`, `protocol.checkpointRead`, `protocol.replayConsume`,
  // `protocol.replayWrite`, `protocol.settlementRead`, `protocol.witnessRead`, and
  // `rev.createReplay` — which is the flattened binding form `law:ffi-flattening` keeps out of a
  // public operation, not `noun.[noun.]verb`.
  test.fails("law:namespace-grammar — a public operation's leaf is one verb", () => {
    const compound = PUBLIC_OPERATIONS.filter((path) => !/^[a-z]+$/.test(last(path)));
    expect(compound).toEqual([]);
  });

  // `test.fails` because `ctx.db.count` and `ctx.db.text` each publish exactly one method under a
  // noun this document registers nowhere. `ctx.db.doc` is exempt: `law:doc-field` registers the
  // noun and mandates `ctx.db.doc.apply` by name, and the prohibition here is aimed at namespaces
  // that only file organization justifies. `ctx.db.set` reaches the two operations it asks for.
  test.fails("law:namespace-grammar — no public namespace exists for one method", () => {
    const direct = (namespace: string): number =>
      PUBLIC_OPERATIONS.filter((path) => path.startsWith(`${namespace}.`))
        .map((path) => path.slice(namespace.length + 1))
        .filter((rest) => !rest.includes(".")).length;
    const minted = PUBLIC_NAMESPACES.filter(
      (namespace) =>
        direct(namespace) === 1 && !REGISTERED_NOUNS.includes(namespace.split(".").at(-1)!),
    );
    expect(minted).toEqual([]);
  });
});

describe("public maintenance vocabulary", () => {
  test("law:maintenance-vocabulary — every canonical maintenance operation is published", () => {
    const absent = MAINTENANCE_VOCABULARY.filter((path) => !COMPONENT.operations.includes(path));
    expect(absent).toEqual([]);
  });

  // `test.fails` because the `rev` namespace publishes `rev.createReplay` and `rev.retain` beyond
  // the canonical eight, so two public maintenance operations are registered nowhere. Each carries
  // a driver-plane argument no application authors — a replay envelope, a settlement `origin` — and
  // the lexicon registers no namespace for a component operation that Convex must publish because
  // the driver calls it from the app's address space, yet which is not application vocabulary.
  test.fails("law:maintenance-vocabulary — the maintenance namespaces publish nothing else", () => {
    const unregistered = ENTITY_OPERATIONS.filter((path) => !MAINTENANCE_VOCABULARY.includes(path));
    expect(unregistered).toEqual([]);
  });
});

describe("the revision noun", () => {
  const REVISION_SYNONYMS = ["history", "branch", "ref"];

  test("law:noun-rev — no public namespace is named history, branch, or ref", () => {
    const misnamed = PUBLIC_NAMESPACES.filter((path) => REVISION_SYNONYMS.includes(last(path)));
    expect(misnamed).toEqual([]);
  });

  test("law:noun-rev — a public revision identity field is spelled revId", () => {
    const identities = [
      ...new Set(
        everyMemberName(declaration(serverClosure, "ComponentApi")).filter(
          (name) => name === "id" || name.endsWith("Id"),
        ),
      ),
    ];
    expect(identities).toContain("revId");
    const misspelled = identities.filter((name) =>
      [...REVISION_SYNONYMS.map((noun) => `${noun}Id`), "revisionId"].includes(name),
    );
    expect(misspelled).toEqual([]);
  });
});

describe("the doc noun", () => {
  test("law:doc-field — the four named spellings are published together", () => {
    const values = constant(valuesClosure, "e");
    const constructors = ts.isTypeReferenceNode(values)
      ? (values.typeArguments?.[0] ?? values)
      : values;
    expect(ts.isTypeLiteralNode(constructors) ? everyMemberName(constructors) : []).toContain(
      "doc",
    );

    const capability = declaration(serverClosure, "docField");
    expect(ts.isFunctionDeclaration(capability)).toBe(true);
    expect(
      ts.isFunctionDeclaration(capability)
        ? capability.parameters.map((parameter) => text(parameter.name))
        : [],
    ).toEqual(["table", "rowId", "field", "projection"]);

    expect(CRDT_WRITERS.operations).toContain("ctx.db.doc.apply");

    const client = declaration(browserClosure, "EmbeddedClient");
    const open = ts.isClassDeclaration(client)
      ? client.members.filter(ts.isMethodDeclaration).find((method) => text(method.name) === "doc")
      : undefined;
    expect(open).toBeDefined();
    expect(text(open!.type!)).toContain("DocHandle");
  });

  test("law:doc-handle-nouns — the handle's nouns are doc and value and its statuses name the three", () => {
    const handle = memberList(browserClosure, "DocHandle");
    expect(handle?.map((member) => text(member.name!))).toEqual(
      expect.arrayContaining(["doc", "value"]),
    );

    const states = members(alias(browserClosure, "DocStatus")).flatMap((member) => {
      const state = property(member, "state")?.type;
      if (state === undefined || !ts.isLiteralTypeNode(state)) return [];
      return ts.isStringLiteral(state.literal) ? [state.literal.text] : [];
    });
    expect(states).toEqual(expect.arrayContaining(["dirty", "rebind", "error"]));
  });

  test("law:doc-crdt-naming — nothing the handle publishes is named crdt", () => {
    const cluster = ["DocHandle", "DocOptions", "DocStatus", "DocRewindCause"];
    const named = [
      ...cluster.flatMap((name) => everyMemberName(declaration(browserClosure, name))),
      ...everyMemberName(declaration(serverClosure, "DocFieldCapability")),
    ];
    expect(named.filter((name) => name.toLowerCase().startsWith("crdt"))).toEqual([]);
  });
});
