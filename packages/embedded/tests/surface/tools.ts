import { declarationClosure } from "../testkit/declarations";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import ts from "typescript";
import { describe, expect, test } from "vitest";

import { nativeModule } from "../testkit/native";

const packageRoot = join(dirname(fileURLToPath(import.meta.url)), "../..");

const nodeClosure = declarationClosure("node.d.mts");

function text(node: ts.Node): string {
  return node.getSourceFile().text.slice(node.getStart(), node.getEnd());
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

describe("the storage binding was read", () => {
  test("the storage methods and the binding are present", () => {
    expect(STORAGE_METHODS.length).toBeGreaterThanOrEqual(30);
    expect(BINDING_METHODS).toEqual(expect.arrayContaining(["Doc.read", "Remote.pull"]));
    expect(declaresRustMethod(BINDING_SOURCE, "manifest_read")).toBe(true);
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
