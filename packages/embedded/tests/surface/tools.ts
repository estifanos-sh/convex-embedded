import { declarationClosure } from "../testkit/declarations";
import { readdirSync, readFileSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { type DataModelFromSchemaDefinition, makeFunctionReference } from "convex/server";
import { v } from "convex/values";
import ts from "typescript";
import { describe, expect, test } from "vitest";

import { DevtoolsSource } from "../../dist/devtools/testing.mjs";
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { defineEmbeddedSchema, replicatedTable } from "@estifanos-sh/convex-embedded/schema";
import { e } from "@estifanos-sh/convex-embedded/values";

import { defineFunctions } from "../testkit/functions";
import { nativeModule } from "../testkit/native";

const packageRoot = join(dirname(fileURLToPath(import.meta.url)), "../..");

const devtoolsClosure = declarationClosure("devtools/testing.d.mts");
const nodeClosure = declarationClosure("node.d.mts");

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
 * Every method the published declarations reach through the named roots, as dotted paths. A
 * method whose answer is a published receiver (`merge.field(at)`) contributes that receiver's
 * paths, the way a port's `Paths` derivation does.
 */
function portMethods(roots: string[]): string[] {
  const found = new Set<string>();
  const walk = (
    declared: readonly ts.TypeElement[],
    path: string[],
    chain: readonly string[],
  ): void => {
    for (const member of declared) {
      if (member.name === undefined) continue;
      const name = text(member.name);
      const type = ts.isMethodSignature(member)
        ? member.type
        : ts.isPropertySignature(member)
          ? member.type
          : undefined;
      if (type === undefined) continue;
      if (ts.isTypeLiteralNode(type)) {
        walk(type.members, [...path, name], chain);
        continue;
      }
      const reference = ts.isTypeReferenceNode(type) ? text(type.typeName) : undefined;
      const nested =
        reference === undefined || chain.includes(reference)
          ? undefined
          : memberList(nodeClosure, reference);
      if (nested !== undefined) walk(nested, [...path, name], [...chain, reference ?? ""]);
      else if (ts.isMethodSignature(member)) found.add([...path, name].join("."));
    }
  };
  for (const root of roots) {
    const declared = memberList(nodeClosure, root);
    if (declared === undefined) throw new Error(`no port root named ${root} is published`);
    walk(declared, [], [root]);
  }
  return [...found].sort();
}

/** `revRead` → `rev_read`: the Rust spelling the law derives from a binding name. */
function snake(name: string): string {
  return name.replace(/[A-Z]/g, (letter) => `_${letter.toLowerCase()}`);
}

/**
 * `StoreBinding` is the port every artifact adapts to and `StorageBackend` adds what only the
 * local process holds, so between them they are the TypeScript half of the FFI seam.
 */
const STORAGE_METHODS = portMethods(["StoreBinding", "StorageBackend"]);
/** The runner is the port a page drives; a browser page reaches it through the worker. */
const RUNNER_METHODS = portMethods(["Runner"]);
/** Every napi class the artifact exports, with its instance methods: the receiver tree. */
const BINDING_CLASSES = Object.entries(nativeModule())
  .filter(
    (entry): entry is [string, { prototype: object }] =>
      /^[A-Z]/.test(entry[0]) && typeof entry[1] === "function",
  )
  .map(([name, cls]) => ({
    name,
    methods: Object.getOwnPropertyNames(cls.prototype)
      .filter((method) => method !== "constructor")
      .sort(),
  }))
  .sort((a, b) => a.name.localeCompare(b.name));
const BINDING_METHODS = BINDING_CLASSES.flatMap(({ name, methods }) =>
  methods.map((method) => `${name}.${method}`),
);
const BINDING_SOURCE = readdirSync(join(packageRoot, "../../crates/node/src"))
  .filter((entry) => entry.endsWith(".rs"))
  .map((entry) => readFileSync(join(packageRoot, "../../crates/node/src", entry), "utf8"))
  .join("\n");
const NATIVE_ADAPTER_SOURCE = readFileSync(join(packageRoot, "src/storage/native.ts"), "utf8");
const EXPO_ADAPTER_SOURCE = readFileSync(join(packageRoot, "src/expo/store.ts"), "utf8");
const BROWSER_PROXY_SOURCE = readFileSync(join(packageRoot, "src/browser/proxy.ts"), "utf8");
const MERGE_FIELD_METHODS = RUNNER_METHODS.filter((path) => path.startsWith("merge.field."));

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
    expect(BINDING_METHODS).toEqual(expect.arrayContaining(["Doc.read", "Remote.pull"]));
    expect(declaresRustMethod(BINDING_SOURCE, "manifest_read")).toBe(true);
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
      const source = new DevtoolsSource(client);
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
        const merge = source.views.merge.get().merge;
        const replication = source.views.replication.get().replication;
        expect(reached).toBe(0);
        expect(merge.fields.map((field) => `${field.field}:${field.kind}`)).toEqual(["body:text"]);
        expect(replication.totals.ticks).toBe(0);
      } finally {
        globalThis.fetch = installedFetch;
        globalThis.WebSocket = installedSocket;
        source.close();
      }
    });
  });

  test("the merge tab names detached and compaction unavailable", async () => {
    await withClient(async (client) => {
      const id = await client.mutation(add, { body: "", title: "one" });
      await client.mutation(typeInto, { id, text: "hello" });
      const source = new DevtoolsSource(client);
      try {
        await source.refresh();
        const unavailable = source.views.merge.get().merge.unavailable.join(" ");
        expect(unavailable).toContain("detached");
        expect(unavailable).toContain("compaction");
      } finally {
        source.close();
      }
    });
  });
});

describe("the storage FFI seam", () => {
  test("every binding method is spelled in the flattened form", () => {
    expect(BINDING_METHODS.filter((name) => !/^[A-Z]\w*\.[a-z][A-Za-z0-9]*$/.test(name))).toEqual(
      [],
    );
  });

  test("the Rust source declares the snake_case twin of every binding method", () => {
    const absent = BINDING_METHODS.filter(
      (name) => !declaresRustMethod(BINDING_SOURCE, snake(name.slice(name.indexOf(".") + 1))),
    );
    expect(absent).toEqual([]);
  });

  test("the store hands out every receiver class the artifact exports", () => {
    const store = BINDING_CLASSES.find(({ name }) => name === "Store");
    const receivers = BINDING_CLASSES.filter(({ name }) => name !== "Store").map(
      ({ name }) => name,
    );
    expect(receivers.length).toBeGreaterThanOrEqual(18);
    const accessors = receivers.map((name) => (name === "Results" ? "result" : name.toLowerCase()));
    expect(accessors.filter((accessor) => !store?.methods.includes(accessor))).toEqual([]);
  });

  /** A binding method as the adapter spells it: the receiver's accessor, then the method. */
  const tablePath = (name: string): string => {
    const receiver = name.slice(0, name.indexOf("."));
    const method = name.slice(name.indexOf(".") + 1);
    return `${receiver === "Results" ? "result" : receiver.toLowerCase()}.${method}`;
  };
  const RECEIVER_ACCESSORS = BINDING_CLASSES.filter(({ name }) => name !== "Store").map(
    ({ name }) => `store.${name === "Results" ? "result" : name.toLowerCase()}`,
  );

  test("the native adapter consumes every binding method, whole receivers included", () => {
    const uncalled = BINDING_METHODS.filter((name) => {
      const receiver = name.slice(0, name.indexOf("."));
      const method = name.slice(name.indexOf(".") + 1);
      const instance = receiver === "Results" ? "result" : receiver.toLowerCase();
      if (receiver === "Store") return !NATIVE_ADAPTER_SOURCE.includes(`native.${method}(`);
      return (
        !NATIVE_ADAPTER_SOURCE.includes(`${instance}.${method}(`) &&
        !NATIVE_ADAPTER_SOURCE.includes(`: native.${instance}()`) &&
        !NATIVE_ADAPTER_SOURCE.includes(`= native.${instance}()`)
      );
    });
    expect(uncalled).toEqual([]);
  });

  /**
   * The table paths only the local process answers: the synchronous clock and store lifecycle,
   * the artifact's one-document fast path and checkpoint demand, and the browser leader fence.
   * Everything else crosses the mobile bridge under its table path.
   */
  const LOCAL_TABLE_PATHS = [
    "clock.read",
    "store.close",
    "doc.commit",
    "fence.write",
    "wal.checkpointDue",
    ...RECEIVER_ACCESSORS,
  ];

  test("every table path crosses the mobile bridge under its own spelling", () => {
    const carried = new Set(
      [...EXPO_ADAPTER_SOURCE.matchAll(/invoke\("([a-z][A-Za-z0-9.]*)"/g)].map(([, path]) => path),
    );
    const paths = BINDING_METHODS.map(tablePath).map((path) =>
      path.startsWith("store.") && !LOCAL_TABLE_PATHS.includes(path) ? path.slice(6) : path,
    );
    const missing = paths.filter((path) => !LOCAL_TABLE_PATHS.includes(path) && !carried.has(path));
    expect(missing).toEqual([]);
    expect(LOCAL_TABLE_PATHS.filter((path) => carried.has(path))).toEqual([]);
    expect(STORAGE_METHODS.length).toBeGreaterThan(0);
  });
});

describe("the browser worker seam", () => {
  /**
   * The runner paths only the page answers: its lifecycle, its subscriptions, and the field
   * handle it composes over the merge port. Everything else crosses the worker under its own path.
   */
  const LOCAL_RUNNER_METHODS = [
    "close",
    "field.open",
    "field.settled",
    "invalidate",
    "rerun",
    "watch",
    "changes.subscribe",
    "connection.subscribe",
    "remote.wake.subscribe",
    "trace.close",
    "trace.open",
    "trace.publish",
    "trace.span",
    "trace.subscribe",
    "trace.commits.subscribe",
  ];

  test("the runner port carries every merge field operation", () => {
    expect(MERGE_FIELD_METHODS).toEqual([
      "merge.field.author",
      "merge.field.has",
      "merge.field.read",
      "merge.field.visibility",
    ]);
    expect(RUNNER_METHODS).toEqual(expect.arrayContaining(MERGE_FIELD_METHODS));
  });

  test("every runner path crosses the worker under its own spelling", () => {
    const crossing = RUNNER_METHODS.filter((path) => !LOCAL_RUNNER_METHODS.includes(path));
    const carried = new Set(
      [...BROWSER_PROXY_SOURCE.matchAll(/invoke\(\s*"([a-z][A-Za-z0-9.]*)"/g)].map(
        ([, path]) => path,
      ),
    );
    expect(crossing.filter((path) => !carried.has(path))).toEqual([]);
    expect(LOCAL_RUNNER_METHODS.filter((path) => carried.has(path))).toEqual([]);
  });
});
