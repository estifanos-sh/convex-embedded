import { declarationClosure } from "../testkit/declarations";
import { readFileSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { type DataModelFromSchemaDefinition, makeFunctionReference } from "convex/server";
import { v } from "convex/values";
import ts from "typescript";
import { describe, expect, test } from "vitest";

import {
  createEmbeddedDevtoolsSource,
  startEmbeddedDevtoolsSink,
} from "@estifanos-sh/convex-embedded/devtools";
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { defineEmbeddedSchema, replicatedTable } from "@estifanos-sh/convex-embedded/schema";
import { e } from "@estifanos-sh/convex-embedded/values";

import { defineFunctions } from "../testkit/functions";
import { nativeModule } from "../testkit/native";

const packageRoot = join(dirname(fileURLToPath(import.meta.url)), "../..");

const devtoolsClosure = declarationClosure("devtools/index.d.mts");
const serverClosure = declarationClosure("server.d.mts");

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

/** The string literals a published union alias admits. */
function literals(closure: ts.SourceFile[], name: string): string[] {
  return members(alias(closure, name)).flatMap((member) =>
    ts.isLiteralTypeNode(member) && ts.isStringLiteral(member.literal) ? [member.literal.text] : [],
  );
}

/**
 * Every method the published declarations reach through the two TypeScript storage roots.
 * `RuntimeStorage` is the contract the execution layer holds and `StorageBackend` adds the
 * lifecycle, so between them they are the TypeScript half of the FFI seam.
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
    walk(declared, [], [root]);
  }
  return [...found].sort();
}

/** `rev.read` → `revRead`: the binding spelling the law derives from a TypeScript storage path. */
function flatten(path: string): string {
  const [head, ...rest] = path.split(".");
  return head! + rest.map((segment) => segment[0]!.toUpperCase() + segment.slice(1)).join("");
}

/** `revRead` → `rev_read`: the Rust spelling the law derives from a binding name. */
function snake(name: string): string {
  return name.replace(/[A-Z]/g, (letter) => `_${letter.toLowerCase()}`);
}

const STORAGE_METHODS = storageMethods();
const BINDING_METHODS = Object.getOwnPropertyNames(
  (nativeModule() as unknown as { Store: { prototype: object } }).Store.prototype,
)
  .filter((name) => name !== "constructor")
  .sort();
const BINDING_SOURCE = readFileSync(join(packageRoot, "../../crates/node/src/lib.rs"), "utf8");
const NATIVE_FIELD_METHODS = (memberList(serverClosure, "NativeFieldSurface") ?? [])
  .filter(ts.isMethodSignature)
  .map((method) => text(method.name))
  .sort();
const BROWSER_PROXY_SOURCE = readFileSync(join(packageRoot, "src/browser/proxy.ts"), "utf8");

const NATIVE_FIELD_OPERATIONS = [
  "mergeChangeList",
  "mergeFieldAuthorExecute",
  "mergeFieldHasPending",
  "mergeFieldVisibilityEncode",
  "mergeManifestRead",
  "mergeMaterializedRead",
  "mergeRefusalCount",
  "mergeRefusalGet",
  "mergeRefusalList",
  "mergeRefusalRemove",
] as const;

const BROWSER_NATIVE_FIELD_COMMANDS = [
  "mergeFieldAuthorExecute",
  "mergeFieldChangeList",
  "mergeFieldHasPending",
  "mergeFieldManifestRead",
  "mergeFieldMaterializedRead",
  "mergeFieldRefusalCount",
  "mergeFieldRefusalGet",
  "mergeFieldRefusalList",
  "mergeFieldRefusalRemove",
  "mergeFieldVisibilityEncode",
] as const;

const DOCUMENTED_TABS = [
  "activity",
  "data",
  "functions",
  "merge",
  "replication",
  "scheduler",
  "storage",
];

const schema = defineEmbeddedSchema({
  notes: replicatedTable({ amount: v.optional(v.int64()), body: e.text(), title: v.string() }),
});
type DataModel = DataModelFromSchemaDefinition<typeof schema>;
const { mutation, query } = defineFunctions<DataModel>().replicated;

const modules = {
  notes: {
    add: mutation({
      args: { body: v.string(), title: v.string() },
      handler: (ctx, args) => ctx.db.insert("notes", args),
    }),
    count: query({
      args: {},
      handler: async (ctx) => (await ctx.db.query("notes").collect()).length,
    }),
    price: mutation({
      args: { amount: v.int64(), body: v.string(), title: v.string() },
      handler: (ctx, args) => ctx.db.insert("notes", args),
    }),
    type: mutation({
      args: { id: v.id("notes"), text: v.string() },
      handler: (ctx, args) =>
        ctx.db.text.splice("notes", args.id, "body", {
          delete: 0,
          index: 0,
          insert: args.text,
        }),
    }),
  },
};

const add = makeFunctionReference<"mutation", { body: string; title: string }, string>("notes:add");
const count = makeFunctionReference<"query", Record<string, never>, number>("notes:count");
const price = makeFunctionReference<
  "mutation",
  { amount: bigint; body: string; title: string },
  string
>("notes:price");
const typeInto = makeFunctionReference<"mutation", { id: string; text: string }, null>(
  "notes:type",
);

/** A deployment-free client: nothing it does can reach a network, so a round trip is attributable. */
async function withClient(run: (client: ConvexEmbeddedClient) => Promise<void>): Promise<void> {
  const root = await mkdtemp(join(tmpdir(), "embedded-tools-"));
  const client = new ConvexEmbeddedClient({
    modules,
    path: join(root, "db.sqlite3"),
    schema,
  });
  try {
    await client.open();
    await run(client);
  } finally {
    await client.close();
    await rm(root, { force: true, recursive: true });
  }
}

const wait = (ms: number): Promise<void> => new Promise((resolve) => setTimeout(resolve, ms));

/**
 * Runs `body` with the process's own `uncaughtException` handling replaced, so a throw the sink
 * raises out of a timer is captured as evidence instead of failing the lane from outside a test.
 */
async function captureRaised(body: () => Promise<void>): Promise<string[]> {
  const raised: string[] = [];
  const installed = process.listeners("uncaughtException");
  process.removeAllListeners("uncaughtException");
  process.on("uncaughtException", (error: unknown) => void raised.push(String(error)));
  try {
    await body();
  } finally {
    process.removeAllListeners("uncaughtException");
    for (const listener of installed) process.on("uncaughtException", listener);
  }
  return raised;
}

/**
 * How a binding method is spelled where the Rust declares it.
 *
 * @remarks
 * The shared `impl Store` macro carries an asyncness slot between `pub` and `fn`, because the same
 * method is `async` for the native binding and synchronous for the wasm one. A pattern anchored on
 * those two tokens being adjacent sees none of the methods the macro declares.
 */
function declaresRustMethod(source: string, snakeName: string): boolean {
  return new RegExp(String.raw`pub (async |\$\(\$asyncness\)\* )?fn ${snakeName}\b`).test(source);
}

describe("the devtools surface and the binding were read", () => {
  test("the view union, the snapshot sections, the storage methods, and the binding are present", () => {
    expect(literals(devtoolsClosure, "EmbeddedDevtoolsView").length).toBeGreaterThanOrEqual(7);
    expect(memberList(devtoolsClosure, "EmbeddedDevtoolsSnapshot")?.length).toBeGreaterThanOrEqual(
      7,
    );
    expect(STORAGE_METHODS.length).toBeGreaterThanOrEqual(30);
    expect(BINDING_METHODS).toEqual(expect.arrayContaining(["docRead", "remotePull"]));
    expect(declaresRustMethod(BINDING_SOURCE, "doc_read")).toBe(true);
  });
});

describe("devtools tab identifiers", () => {
  test("the published view union is exactly the seven documented tabs", () => {
    expect(literals(devtoolsClosure, "EmbeddedDevtoolsView").slice().sort()).toEqual(
      DOCUMENTED_TABS,
    );
  });

  test("the snapshot carries a section named for every documented tab", () => {
    const sections = (memberList(devtoolsClosure, "EmbeddedDevtoolsSnapshot") ?? []).map((member) =>
      text(member.name!),
    );
    expect(DOCUMENTED_TABS.filter((tab) => !sections.includes(tab))).toEqual([]);
  });
});

describe("the tabs that read the device only", () => {
  test("neither the merge nor the replication tab issues a network round trip", async () => {
    await withClient(async (client) => {
      const id = await client.mutation(add, { body: "", title: "one" });
      await client.mutation(typeInto, { id, text: "hello" });
      const source = createEmbeddedDevtoolsSource(client);
      const installedFetch = globalThis.fetch;
      const installedSocket = globalThis.WebSocket;
      let reached = 0;
      globalThis.fetch = ((): never => {
        reached += 1;
        throw new Error("a device-only devtools tab reached the network");
      }) as typeof fetch;
      globalThis.WebSocket = class {
        constructor() {
          reached += 1;
          throw new Error("a device-only devtools tab opened a socket");
        }
      } as unknown as typeof WebSocket;
      try {
        await source.refresh();
        const merge = source.getSnapshot("merge").merge;
        const replication = source.getSnapshot("replication").replication;
        expect(reached).toBe(0);
        expect(merge.fields.map((field) => `${field.field}:${field.kind}`)).toEqual(["body:text"]);
        expect(replication.totals.ticks).toBe(0);
      } finally {
        globalThis.fetch = installedFetch;
        globalThis.WebSocket = installedSocket;
        source.dispose();
      }
    });
  });

  test("the merge tab names detached and compaction unavailable", async () => {
    await withClient(async (client) => {
      const id = await client.mutation(add, { body: "", title: "one" });
      await client.mutation(typeInto, { id, text: "hello" });
      const source = createEmbeddedDevtoolsSource(client);
      try {
        await source.refresh();
        const unavailable = source.getSnapshot("merge").merge.unavailable.join(" ");
        expect(unavailable).toContain("detached");
        expect(unavailable).toContain("compaction");
      } finally {
        source.dispose();
      }
    });
  });
});

describe("best-effort devtools forwarding", () => {
  test("a collector that refuses every batch is dropped after one attempt", async () => {
    let delivered = 0;
    let refused = 0;
    const installed = globalThis.fetch;
    globalThis.fetch = ((): Promise<Response> => {
      delivered += 1;
      return Promise.resolve(new Response(null, { status: 204 }));
    }) as typeof fetch;
    try {
      await withClient(async (client) => {
        const sink = startEmbeddedDevtoolsSink(client);
        for (let index = 0; index < 5; index += 1) {
          await client.mutation(add, { body: "", title: `n${index}` });
          await wait(150);
        }
        await wait(300);
        sink.stop();
      });
      expect(delivered).toBeGreaterThan(1);

      globalThis.fetch = ((): Promise<Response> => {
        refused += 1;
        return Promise.reject(new Error("no collector is mounted"));
      }) as typeof fetch;
      await withClient(async (client) => {
        const sink = startEmbeddedDevtoolsSink(client);
        for (let index = 0; index < 5; index += 1) {
          await client.mutation(add, { body: "", title: `n${index}` });
          await wait(150);
        }
        await wait(300);
        sink.stop();
        expect(refused).toBe(1);
        expect(await client.query(count, {})).toBe(5);
      });
    } finally {
      globalThis.fetch = installed;
    }
  });

  test("a client operation the sink cannot forward still settles", async () => {
    const installed = globalThis.fetch;
    globalThis.fetch = (() => Promise.resolve(new Response(null, { status: 204 }))) as typeof fetch;
    try {
      await captureRaised(async () => {
        await withClient(async (client) => {
          const sink = startEmbeddedDevtoolsSink(client);
          const id = await client.mutation(price, { amount: 2n, body: "", title: "one" });
          await wait(300);
          sink.stop();
          expect([id.length > 0, await client.query(count, {})]).toEqual([true, 1]);
        });
      });
    } finally {
      globalThis.fetch = installed;
    }
  });

  test("forwarding raises nothing into the application", async () => {
    const installed = globalThis.fetch;
    globalThis.fetch = (() => Promise.resolve(new Response(null, { status: 204 }))) as typeof fetch;
    let raised: string[] = [];
    try {
      raised = await captureRaised(async () => {
        await withClient(async (client) => {
          const sink = startEmbeddedDevtoolsSink(client);
          for (let index = 0; index < 3; index += 1) {
            await client.mutation(price, { amount: 2n, body: "", title: `n${index}` });
            await wait(200);
          }
          await wait(300);
          sink.stop();
        });
      });
    } finally {
      globalThis.fetch = installed;
    }
    expect(raised).toEqual([]);
  });
});

describe("the storage FFI seam", () => {
  test("every binding method is spelled in the flattened form", () => {
    expect(BINDING_METHODS.filter((name) => !/^[a-z][A-Za-z0-9]*$/.test(name))).toEqual([]);
  });

  test("the Rust source declares the snake_case twin of every binding method", () => {
    const absent = BINDING_METHODS.filter(
      (name) => !declaresRustMethod(BINDING_SOURCE, snake(name)),
    );
    expect(absent).toEqual([]);
  });

  /**
   * `mutation.write` has no binding twin: the adapter composes it from `mutationCacheWrite` and
   * `mutationCacheRead`, which is why `mutationWrite` left the FFI. The second assertion is what
   * keeps this a named exception rather than a relaxed rule — restoring the twin makes the entry
   * itself go red, so the list cannot outlive the reason for it. `candidate` is the setup
   * driver's view of the migration bindings: each step composes `prepareStoreSetup` or one
   * `migration*Step` call with its error mapping.
   */
  const COMPOSED_STORAGE_METHODS = [
    "mutation.write",
    "commitOneDocWrite",
    ...[
      "prepare",
      "copy",
      "bind",
      "materialize",
      "unbind",
      "complete",
      "policy",
      "validate",
      "delete",
      "finalizePrepare",
      "finalize",
    ].map((step) => `candidate.${step}`),
    ...NATIVE_FIELD_OPERATIONS.map((operation) => `nativeField.${operation}`),
  ];

  test("native field operations agree across TypeScript, Node, and the browser worker", () => {
    expect(NATIVE_FIELD_METHODS).toEqual(NATIVE_FIELD_OPERATIONS);
    expect(
      BINDING_METHODS.filter((name) => NATIVE_FIELD_OPERATIONS.includes(name as never)),
    ).toEqual(NATIVE_FIELD_OPERATIONS);
    const storageOperations = STORAGE_METHODS.filter((path) => path.startsWith("nativeField."))
      .map((path) => path.slice("nativeField.".length))
      .sort();
    expect(storageOperations).toEqual(NATIVE_FIELD_OPERATIONS);
    for (const operation of BROWSER_NATIVE_FIELD_COMMANDS) {
      expect(BROWSER_PROXY_SOURCE).toContain(`"${operation}"`);
    }
  });

  test("every storage method flattens to its binding spelling", () => {
    const drifted = STORAGE_METHODS.filter(
      (path) =>
        !COMPOSED_STORAGE_METHODS.includes(path) && !BINDING_METHODS.includes(flatten(path)),
    );
    expect(drifted).toEqual([]);
    const twinned = COMPOSED_STORAGE_METHODS.filter((path) =>
      BINDING_METHODS.includes(flatten(path)),
    );
    expect(twinned).toEqual([]);
  });
});
