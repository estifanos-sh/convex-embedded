import { declarationClosure } from "../testkit/declarations";
import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, describe, expect, test } from "vitest";

const packageRoot = join(dirname(fileURLToPath(import.meta.url)), "../..");
const packageJson = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as {
  exports: Record<string, unknown>;
  files: string[];
  name: string;
};
const temporary: string[] = [];

afterEach(() => {
  for (const path of temporary.splice(0)) rmSync(path, { force: true, recursive: true });
});

type EntrypointClass =
  | "stable app API"
  | "version-coupled tooling"
  | "experimental devtools"
  | "generated-only";

interface EntrypointContract {
  class: EntrypointClass;
  signatures?: readonly string[];
}

const ENTRYPOINTS = {
  bundler: {
    class: "version-coupled tooling",
    signatures: [
      "declare function analyzeEmbeddedSchema(schema: AnalyzableSchema): EmbeddedSchemaAnalysis;",
      "declare function generateEmbedded(input: EmbeddedBundleInput): Promise<GenerateEmbeddedResult>;",
      "declare function renderEmbeddedGenerated(bundle: EmbeddedBundleResult): string;",
    ],
  },
  browser: {
    class: "stable app API",
    signatures: [
      "declare class ConvexEmbeddedClient extends EmbeddedClient {",
      "declare function createConvexEmbeddedUploadFetch(client: EmbeddedClient, options?: ConvexEmbeddedUploadFetchOptions): ConvexEmbeddedUploadFetch;",
    ],
  },
  bun: {
    class: "stable app API",
    signatures: [
      "declare class ConvexEmbeddedClient extends NativeEmbeddedClient {",
      "declare class NativeEmbeddedClient extends EmbeddedClient {",
    ],
  },
  "bun/native": {
    class: "stable app API",
    signatures: ["declare const native: unknown;"],
  },
  devtools: {
    class: "experimental devtools",
    signatures: [
      "declare function mountEmbeddedDevtools(client: EmbeddedClient, options?: MountEmbeddedDevtoolsOptions): MountedEmbeddedDevtools;",
    ],
  },
  "devtools/vite": {
    class: "experimental devtools",
    signatures: [
      "declare function embeddedDevtools(config?: EmbeddedDevtoolsSinkFileOptions & TanStackDevtoolsViteConfig): EmbeddedDevtoolsVitePlugins;",
    ],
  },
  node: {
    class: "stable app API",
    signatures: [
      "declare class ConvexEmbeddedClient extends NativeEmbeddedClient {",
      "declare class NativeEmbeddedClient extends EmbeddedClient {",
    ],
  },
  expo: {
    class: "stable app API",
    signatures: ["declare class ConvexEmbeddedClient extends EmbeddedClient {"],
  },
  metro: {
    class: "version-coupled tooling",
    signatures: [
      "declare function withConvexEmbedded<Config extends MetroConfigShape>(config: Config, options: ConvexEmbeddedMetroOptions): Promise<Config>;",
    ],
  },
  values: {
    class: "stable app API",
    signatures: ["declare const e: Readonly<{"],
  },
  schema: {
    class: "stable app API",
    signatures: [
      "declare function defineEmbeddedSchema<Tables extends GenericSchema>(tables: Tables, options?: DefineSchemaOptions<true>): EmbeddedSchemaDefinition<Tables>;",
      "declare function localTable<DocumentSchema extends EmbeddedFields>(documentSchema: DocumentSchema): LocalTableDefinition",
    ],
  },
  "convex.config": {
    class: "version-coupled tooling",
    signatures: [
      'declare const component: import("convex/server").ComponentDefinition<any, {}>;',
      "export { component as default };",
    ],
  },
  "convex.config.js": {
    class: "version-coupled tooling",
    signatures: [
      'declare const component: import("convex/server").ComponentDefinition<any, {}>;',
      "export { component as default };",
    ],
  },
  "_generated/component.js": {
    class: "generated-only",
    signatures: ["type ComponentApi<Name extends string | undefined = string | undefined> = {"],
  },
  server: {
    class: "stable app API",
    signatures: [
      "declare function defineEmbedded<Schema extends EmbeddedSchemaDefinition>(options: DefineEmbeddedOptions<Schema>): DefinedEmbedded<Schema>;",
    ],
  },
  local: {
    class: "stable app API",
    signatures: [
      'readonly placement: "local";',
      "type LocalBuilders<DataModel extends GenericDataModel> = {",
      'internalAction: LocalBuilder<"action", DataModel, "internal">;',
    ],
  },
  "internal/local": {
    class: "generated-only",
    signatures: [
      "declare function defineLocal<Schema extends EmbeddedSchemaDefinition>(schema: Schema): LocalBuilders<DeviceDataModel<Schema>>;",
      "declare function stampLocal(moduleId: string, exports: Record<string, unknown>): void;",
      "declare function stampLocal(moduleId: string, graphHash: string, exports: Record<string, unknown>): void;",
    ],
  },
  text: {
    class: "stable app API",
    signatures: [
      "declare function createTextField<R>(options: TextFieldOptions<R>): TextFieldWriter;",
    ],
  },
  unplugin: {
    class: "version-coupled tooling",
    signatures: ["declare const convexEmbeddedUnplugin: ConvexEmbeddedUnplugin;"],
  },
  vite: {
    class: "version-coupled tooling",
    signatures: [
      'declare function convexEmbedded(options: ConvexEmbeddedPluginOptions): Array<VitePlugin | ReturnType<ConvexEmbeddedUnplugin["vite"]>>;',
    ],
  },
  "package.json": { class: "version-coupled tooling" },
} as const satisfies Record<string, EntrypointContract>;

interface ExportEntry {
  dts: string;
  name: string;
  specifier: string;
}

function typedExportEntries(): ExportEntry[] {
  return Object.entries(packageJson.exports).flatMap(([key, value]) => {
    if (typeof value !== "object" || value === null) return [];
    const record = value as Record<string, unknown>;
    const types = declarationPath(record);
    if (types === undefined) return [];
    const name = key === "." ? "." : key.replace(/^\.\//, "");
    const specifier = key === "." ? packageJson.name : `${packageJson.name}${key.slice(1)}`;
    return [{ dts: types.replace(/^\.\//, ""), name, specifier }];
  });
}

function declarationPath(record: Record<string, unknown>): string | undefined {
  if (typeof record.types === "string") return declarationFile(record.types);
  for (const condition of ["import", "require", "default"]) {
    const value = record[condition];
    if (typeof value !== "object" || value === null) continue;
    const types = (value as Record<string, unknown>).types;
    if (typeof types === "string") return declarationFile(types);
  }
  return undefined;
}

function declarationFile(value: string): string | undefined {
  return value.startsWith("./dist/") && /\.d\.[cm]ts$/.test(value) ? value : undefined;
}

function normalize(source: string): string {
  return source.replace(/\s+/g, " ").trim();
}

const ENTRIES = typedExportEntries();
const require = createRequire(import.meta.url);

describe("package entrypoint contract", () => {
  test("classifies every exported package path", () => {
    const actual = Object.keys(packageJson.exports)
      .map((key) => (key === "." ? "." : key.replace(/^\.\//, "")))
      .sort();
    expect(Object.keys(ENTRYPOINTS).sort()).toEqual(actual);
    expect(Object.values(ENTRYPOINTS).map((entry) => entry.class)).toEqual(
      expect.arrayContaining([
        "stable app API",
        "version-coupled tooling",
        "experimental devtools",
        "generated-only",
      ]),
    );
  });

  for (const entry of ENTRIES) {
    const contract: EntrypointContract = ENTRYPOINTS[entry.name as keyof typeof ENTRYPOINTS];
    const signatures = contract.signatures;
    if (signatures === undefined) continue;

    test(`${contract.class}: ${entry.name} declares its pinned signatures`, () => {
      const closure = normalize(
        declarationClosure(entry.dts.slice("dist/".length))
          .map((source) => source.text)
          .join("\n"),
      );
      for (const signature of signatures) {
        expect(closure).toContain(normalize(signature));
      }
    });
  }

  test("bundler entrypoints expose tooling without internal helpers or redundant aliases", async () => {
    const bundler = await import("@estifanos-sh/convex-embedded/bundler");
    expect(Object.keys(bundler).sort()).toEqual([
      "analyzeEmbeddedSchema",
      "createEmbeddedBundle",
      "generateEmbedded",
      "renderEmbeddedGenerated",
    ]);
    const unplugin = await import("@estifanos-sh/convex-embedded/unplugin");
    expect(Object.keys(unplugin).sort()).toEqual(["convexEmbeddedUnplugin", "default"]);
    expect(unplugin.default).toBe(unplugin.convexEmbeddedUnplugin);
  });

  test("the public local entry is types-only", async () => {
    const local = await import("@estifanos-sh/convex-embedded/local");
    expect(Object.keys(local)).toEqual([]);
  });

  test("the generated-only local entry exposes only generated runtime helpers", async () => {
    const internal = await import("@estifanos-sh/convex-embedded/internal/local");
    expect(Object.keys(internal).sort()).toEqual([
      "createLocalFacade",
      "defineLocal",
      "stampLocal",
    ]);
  });

  test("every client entry publishes the four declared-root handle types", () => {
    for (const entry of ["browser", "node", "bun", "expo"] as const) {
      const name = entry === "expo" ? "expo/index.d.mts" : `${entry}.d.mts`;
      const declaration = readFileSync(join(packageRoot, "dist", name), "utf8");
      const closure = declarationClosure(name)
        .map((source) => source.text)
        .join("\n");
      expect(declaration).toMatch(
        /export \{[^}]*CountHandle[^}]*DocHandle[^}]*SetHandle[^}]*TextHandle[^}]*\}/s,
      );
      expect(closure).toContain("doc<");
      expect(closure).toContain("text<");
      expect(closure).toContain("count<");
      expect(closure).toContain("set<");
      expect(closure).toContain("type DocHandle<");
      expect(closure).toContain("type TextHandle");
      expect(closure).toContain("type CountHandle");
      expect(closure).toContain("type SetHandle");
      expect(closure).toContain(
        'readonly ["register", "count", "set", "map", "sequence", "text", "tree"]',
      );
      expect(closure).toContain("interface DocOptions<");
      expect(closure).not.toMatch(
        /CollaborativeDocument|createDocument|onDocument|onStatus|\bLoro\b/i,
      );
    }
  });

  test("Node-safe tooling entries are safe to import", async () => {
    for (const entry of ENTRIES) {
      if (
        !["bundler", "devtools", "devtools/vite", "local", "metro", "unplugin", "vite"].includes(
          entry.name,
        )
      ) {
        continue;
      }
      await import(entry.specifier);
    }
  });

  test("the Metro package entry is safe to require from CommonJS", () => {
    const metro = require("@estifanos-sh/convex-embedded/metro") as Record<string, unknown>;
    expect(typeof metro.withConvexEmbedded).toBe("function");
  });

  test("schema-definition package entries are safe to require from CommonJS", () => {
    const schema = require("@estifanos-sh/convex-embedded/schema") as Record<string, unknown>;
    const values = require("@estifanos-sh/convex-embedded/values") as Record<string, unknown>;

    expect(typeof schema.defineEmbeddedSchema).toBe("function");
    expect(typeof schema.replicatedTable).toBe("function");
    expect(typeof schema.localTable).toBe("function");
    expect(values.e).toEqual(
      expect.objectContaining({
        count: expect.any(Function),
        local: expect.any(Function),
        remote: expect.any(Function),
        set: expect.any(Function),
        text: expect.any(Function),
      }),
    );
  });

  test("CommonJS schema artifacts and their shared chunks are published", () => {
    expect(packageJson.files).toEqual(
      expect.arrayContaining([
        "dist/*-*.cjs",
        "dist/*-*.d.cts",
        "dist/schema.cjs",
        "dist/schema.d.cts",
        "dist/values.cjs",
        "dist/values.d.cts",
      ]),
    );
  });

  test("published metadata names only current package paths", () => {
    for (const path of packageJson.files) {
      if (path.includes("*")) continue;
      expect(existsSync(join(packageRoot, path)), path).toBe(true);
    }
    for (const path of exportPaths(packageJson.exports)) {
      expect(existsSync(join(packageRoot, path.slice(2))), path).toBe(true);
    }
  });

  test("a packed consumer has the intended local and bundler APIs", () => {
    const destination = mkdtempSync(join(tmpdir(), "convex-embedded-entrypoint-tarball-"));
    const consumer = mkdtempSync(join(tmpdir(), "convex-embedded-entrypoint-consumer-"));
    temporary.push(destination, consumer);
    execFileSync(
      "pnpm",
      ["--config.ignore-scripts=true", "pack", "--pack-destination", destination],
      {
        cwd: packageRoot,
        stdio: "pipe",
      },
    );
    const tarball = readdirSync(destination).find((file) => file.endsWith(".tgz"));
    if (tarball === undefined) throw new Error("pnpm pack did not create a package tarball");

    writeFileSync(
      join(consumer, "package.json"),
      JSON.stringify({ name: "embedded-entrypoint-consumer", private: true, type: "module" }),
    );
    const installed = join(consumer, "node_modules", "@estifanos-sh", "convex-embedded");
    mkdirSync(dirname(installed), { recursive: true });
    execFileSync("tar", ["-xzf", join(destination, tarball), "-C", consumer], { stdio: "pipe" });
    renameSync(join(consumer, "package"), installed);
    symlinkSync(
      resolve(dirname(require.resolve("convex")), "../.."),
      join(consumer, "node_modules", "convex"),
      "dir",
    );
    writeFileSync(
      join(consumer, "tsconfig.json"),
      JSON.stringify({
        compilerOptions: {
          module: "NodeNext",
          moduleResolution: "NodeNext",
          noEmit: true,
          skipLibCheck: true,
          strict: true,
          target: "ES2022",
        },
      }),
    );
    writeFileSync(
      join(consumer, "index.ts"),
      `import {
  analyzeEmbeddedSchema,
  generateEmbedded,
  type EmbeddedSchemaAnalysis,
} from "@estifanos-sh/convex-embedded/bundler";
import { defineEmbeddedSchema } from "@estifanos-sh/convex-embedded/schema";
import { e } from "@estifanos-sh/convex-embedded/values";
import {
  countField,
  docField,
  setField,
  textField,
} from "@estifanos-sh/convex-embedded/server";
import type { LocalBuilders } from "@estifanos-sh/convex-embedded/local";
import type {
  ConvexEmbeddedClient as BrowserClient,
  CountHandle as BrowserCountHandle,
  DocHandle as BrowserDocHandle,
  SetHandle as BrowserSetHandle,
  TextHandle as BrowserTextHandle,
} from "@estifanos-sh/convex-embedded/browser";
import type {
  ConvexEmbeddedClient as BunClient,
  CountHandle as BunCountHandle,
  DocHandle as BunDocHandle,
  SetHandle as BunSetHandle,
  TextHandle as BunTextHandle,
} from "@estifanos-sh/convex-embedded/bun";
import type {
  ConvexEmbeddedClient as ExpoClient,
  CountHandle as ExpoCountHandle,
  DocHandle as ExpoDocHandle,
  SetHandle as ExpoSetHandle,
  TextHandle as ExpoTextHandle,
} from "@estifanos-sh/convex-embedded/expo";
import type {
  ConvexEmbeddedClient as NodeClient,
  CountHandle as NodeCountHandle,
  DocHandle as NodeDocHandle,
  SetHandle as NodeSetHandle,
  TextHandle as NodeTextHandle,
} from "@estifanos-sh/convex-embedded/node";

export type LocalContract = LocalBuilders<any>;

const analysis: EmbeddedSchemaAnalysis = analyzeEmbeddedSchema(defineEmbeddedSchema({}));
const declared = [
  docField<{ title: string }>("documents", "documents:1", "body"),
  textField("documents", "documents:1", "text"),
  countField("documents", "documents:1", "count"),
  setField<string>("documents", "documents:1", "tags"),
] as const;
const schemaValues = [e.doc({ isConvexValidator: true } as never), e.text(), e.count(), e.set({
  isConvexValidator: true,
} as never)];

type Same<Left, Right> =
  (<Value>() => Value extends Left ? 1 : 2) extends <Value>() => Value extends Right ? 1 : 2
    ? true
    : false;
type Assert<Value extends true> = Value;
type RootKeys<Client> = Extract<keyof Client, "doc" | "text" | "count" | "set" | "register" | "sequence" | "tree">;
type RootSurface = "doc" | "text" | "count" | "set";
type PlatformRoots = [
  Assert<Same<RootKeys<BrowserClient>, RootSurface>>,
  Assert<Same<RootKeys<NodeClient>, RootSurface>>,
  Assert<Same<RootKeys<BunClient>, RootSurface>>,
  Assert<Same<RootKeys<ExpoClient>, RootSurface>>,
];
type PlatformHandles = [
  Assert<Same<BrowserDocHandle<Record<string, never>>, NodeDocHandle<Record<string, never>>>>,
  Assert<Same<BrowserDocHandle<Record<string, never>>, BunDocHandle<Record<string, never>>>>,
  Assert<Same<BrowserDocHandle<Record<string, never>>, ExpoDocHandle<Record<string, never>>>>,
  Assert<Same<BrowserTextHandle, NodeTextHandle>>,
  Assert<Same<BrowserTextHandle, BunTextHandle>>,
  Assert<Same<BrowserTextHandle, ExpoTextHandle>>,
  Assert<Same<BrowserCountHandle, NodeCountHandle>>,
  Assert<Same<BrowserCountHandle, BunCountHandle>>,
  Assert<Same<BrowserCountHandle, ExpoCountHandle>>,
  Assert<Same<BrowserSetHandle<string>, NodeSetHandle<string>>>,
  Assert<Same<BrowserSetHandle<string>, BunSetHandle<string>>>,
  Assert<Same<BrowserSetHandle<string>, ExpoSetHandle<string>>>,
];
function dynamicContainers(field: BrowserDocHandle<Record<string, never>>): void {
  void field.group.create((group) => {
    const register = group.container.create("register");
    const count = group.container.create("count");
    const set = group.container.create("set");
    const map = group.container.create("map");
    const sequence = group.container.create("sequence");
    const text = group.container.create("text");
    const tree = group.container.create("tree");
    group.register.assign({ target: register, value: "register" });
    group.count.add({ target: count, delta: 1n });
    group.set.add({ target: set, value: "set" });
    group.map.assign({ target: map, key: "text", value: text });
    const sequenceEntry = group.sequence.insert({ target: sequence, at: { type: "start" }, value: "sequence" });
    group.sequence.move({ target: sequence, element: sequenceEntry.id, at: { type: "end" } });
    group.sequence.retract({ target: sequence, element: sequenceEntry.id });
    group.text.insert({ target: text, at: { type: "start" }, text: "text" });
    const treeEntry = group.tree.insert({ target: tree, parent: null, at: { type: "start" }, value: map });
    group.tree.move({ target: tree, node: treeEntry.id, parent: null, at: { type: "end" } });
    group.tree.retract({ target: tree, node: treeEntry.id });
    return null;
  });
}
function typedSetRoot(field: BrowserSetHandle<string>): void {
  void field.group.create((group) => {
    group.set.add({ target: group.root, value: "member" });
    // @ts-expect-error A declared set root rejects values outside its member type.
    group.set.add({ target: group.root, value: 1 });
    return null;
  });
}
function generate(embedded: EmbeddedSchemaAnalysis) {
  return generateEmbedded({ analysis: embedded });
}
void [analysis, declared, dynamicContainers, generate, schemaValues, typedSetRoot];
void (null as unknown as PlatformRoots);
void (null as unknown as PlatformHandles);

// @ts-expect-error Generated modules, not app code, own the builder factory.
import { defineLocal } from "@estifanos-sh/convex-embedded/local";
// @ts-expect-error Generated modules export the schema-bound local value.
import { local } from "@estifanos-sh/convex-embedded/local";
// @ts-expect-error Local stamping stays package-private.
import { stampLocal } from "@estifanos-sh/convex-embedded/local";
// @ts-expect-error Local references stay package-private.
import { localReferenceName } from "@estifanos-sh/convex-embedded/local";
// @ts-expect-error The marker is package-private.
import { EMBEDDED_LOCAL_REFERENCE } from "@estifanos-sh/convex-embedded/local";
// @ts-expect-error Register stays package-private.
import type { Register } from "@estifanos-sh/convex-embedded/local";

void [defineLocal, local, stampLocal, localReferenceName, EMBEDDED_LOCAL_REFERENCE];
`,
    );
    writeFileSync(
      join(consumer, "runtime.mjs"),
      `import * as local from "@estifanos-sh/convex-embedded/local";
import { analyzeEmbeddedSchema } from "@estifanos-sh/convex-embedded/bundler";
if (Object.keys(local).length !== 0) throw new Error("public local runtime exports must be empty");
if (typeof analyzeEmbeddedSchema !== "function") throw new Error("bundler analyzer must be public");
`,
    );

    execFileSync(
      process.execPath,
      // TypeScript 7 keeps `bin.tsc` but no longer exports "./bin/tsc", so resolve the
      // package root and join rather than asking the resolver for a subpath that is not exported.
      [
        resolve(dirname(require.resolve("typescript/package.json")), "bin/tsc"),
        "--project",
        "tsconfig.json",
      ],
      {
        cwd: consumer,
        stdio: "pipe",
      },
    );
    execFileSync(process.execPath, ["runtime.mjs"], { cwd: consumer, stdio: "pipe" });
  }, 30_000);
});

function exportPaths(value: unknown): string[] {
  if (typeof value === "string") return value.startsWith("./") ? [value] : [];
  if (value === null || typeof value !== "object") return [];
  return Object.values(value).flatMap(exportPaths);
}
