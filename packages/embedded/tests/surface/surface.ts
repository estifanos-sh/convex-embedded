import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, describe, expect, test } from "vitest";
import { Scratch } from "../testkit/scratch";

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

const ENTRIES = typedExportEntries();
const require = createRequire(import.meta.url);

describe("package entrypoint contract", () => {
  test("bundler entrypoints expose tooling without internal helpers or redundant aliases", async () => {
    const bundler = await import("@estifanos-sh/convex-embedded/bundler");
    expect(Object.keys(bundler).sort()).toEqual(["Bundle", "Project"]);
    const unplugin = await import("@estifanos-sh/convex-embedded/unplugin");
    expect(Object.keys(unplugin).sort()).toEqual(["convexEmbeddedUnplugin", "default"]);
    expect(unplugin.default).toBe(unplugin.convexEmbeddedUnplugin);
  });

  test("the generated-only local entry exposes only generated runtime helpers", async () => {
    const internal = await import("@estifanos-sh/convex-embedded/internal/local");
    expect(Object.keys(internal).sort()).toEqual(["defineLocal", "localFacade", "stampLocal"]);
  });

  test("Node-safe tooling entries are safe to import", async () => {
    for (const entry of ENTRIES) {
      if (!["bundler", "devtools", "local", "metro", "unplugin", "vite"].includes(entry.name)) {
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

  test("every component module that registers functions ships in dist", () => {
    const source = join(packageRoot, "src/component");
    const registers = /^export const \w+ = (?:internal)?(?:mutation|query|action)\b/m;
    const modules = readdirSync(source)
      .filter((file) => file.endsWith(".ts"))
      .filter((file) => registers.test(readFileSync(join(source, file), "utf8")));
    expect(modules.length).toBeGreaterThan(0);
    for (const file of modules) {
      const shipped = join(packageRoot, "dist/component", file.replace(/\.ts$/, ".js"));
      expect(existsSync(shipped), shipped).toBe(true);
    }
  });

  test("published metadata names only current package paths", () => {
    for (const path of packageJson.files) {
      // The mobile libraries are release artifacts; `tool build mobile verify` checks them.
      if (path.includes("*") || path.startsWith("native/")) continue;
      expect(existsSync(join(packageRoot, path)), path).toBe(true);
    }
    for (const path of exportPaths(packageJson.exports)) {
      expect(existsSync(join(packageRoot, path.slice(2))), path).toBe(true);
    }
  });

  test("the browser entries load only what an app's convex/browser client already does", () => {
    const dist = join(packageRoot, "dist");
    const relative = /(?:\bfrom\s*|\bimport\s*\(\s*|new URL\(\s*)"(\.{1,2}\/[^"]+\.m?js)"/g;
    const server =
      /(?:import\s*(?:\{([^}]*)\}\s*from\s*)?|export\s*[^;]*?from\s*|import\s*\(\s*)"(convex\/server|convex-helpers\/server[^"]*)"/g;
    // Open decision: the device evaluates the app's schema, and `schema/define.ts` (with the
    // component schema it embeds) builds it through Convex's own schema builders. Whether the
    // device gets its own builders or a schema the bundler plugin serializes is the user's call.
    const builders = new Set(["defineSchema", "defineTable", "docValidator"]);
    const schemaChunk = (source: string): boolean =>
      source.includes("//#region src/schema/define.ts") ||
      source.includes("//#region src/component/schema.ts");
    const pending = ["browser.mjs", "browser-embedded.mjs", "thread/browser-worker.mjs"];
    const seen = new Set<string>();
    const found: string[] = [];
    for (let file = pending.pop(); file !== undefined; file = pending.pop()) {
      if (seen.has(file)) continue;
      seen.add(file);
      const source = readFileSync(join(dist, file), "utf8");
      for (const [, specifier] of source.matchAll(relative)) {
        pending.push(join(dirname(file), specifier));
      }
      for (const [statement, bindings] of source.matchAll(server)) {
        const names = (bindings ?? "").split(",").map((name) => name.trim().split(/\s+as\s+/)[0]);
        const allowed =
          bindings !== undefined &&
          schemaChunk(source) &&
          names.every((name) => builders.has(name));
        if (!allowed) found.push(`${file}: ${statement}`);
      }
    }
    expect(seen.size).toBeGreaterThan(3);
    expect(found).toEqual([]);
  });

  test("a packed consumer has the intended local and bundler APIs", () => {
    const destination = Scratch.directory("convex-embedded-entrypoint-tarball-");
    const consumer = Scratch.directory("convex-embedded-entrypoint-consumer-");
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
    symlinkSync(
      dirname(require.resolve("oxc-parser/package.json")),
      join(consumer, "node_modules", "oxc-parser"),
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
  Bundle,
  Project,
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
import type { Local } from "@estifanos-sh/convex-embedded/local";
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

export type LocalContract = Local<any>;

const analysis: EmbeddedSchemaAnalysis = defineEmbeddedSchema({}).analysis;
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
type RootKeys<Client> = Extract<keyof Client, "doc" | "text" | "count" | "set" | "cell" | "sequence" | "tree">;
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
  void field.author((group) => {
    const cell = group.cell();
    const count = group.count();
    const set = group.set();
    const map = group.map();
    const sequence = group.sequence();
    const text = group.text();
    const tree = group.tree();
    group.cell.assign({ target: cell, value: "cell" });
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
  void field.author((group) => {
    group.set.add({ target: group.root, value: "member" });
    // @ts-expect-error A declared set root rejects values outside its member type.
    group.set.add({ target: group.root, value: 1 });
    return null;
  });
}
function generate(embedded: EmbeddedSchemaAnalysis) {
  return Bundle.open(new Project({ analysis: embedded }));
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
// @ts-expect-error The marker is package-private.
import { EMBEDDED_LOCAL_REFERENCE } from "@estifanos-sh/convex-embedded/local";
// @ts-expect-error Cell stays package-private.
import type { Cell } from "@estifanos-sh/convex-embedded/local";

void [defineLocal, local, stampLocal, EMBEDDED_LOCAL_REFERENCE];
`,
    );
    writeFileSync(
      join(consumer, "runtime.mjs"),
      `import * as local from "@estifanos-sh/convex-embedded/local";
import { Project } from "@estifanos-sh/convex-embedded/bundler";
if (Object.keys(local).length !== 0) throw new Error("public local runtime exports must be empty");
if (typeof Project !== "function") throw new Error("bundler project must be public");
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
