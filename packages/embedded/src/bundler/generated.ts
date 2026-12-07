import { mkdir, readFile, readdir, rename, rm, writeFile } from "node:fs/promises";
import path from "node:path";

import { EmbeddedDefinitionError } from "../lib/error";
import { encodeAnalysis, type SerializedAnalysis } from "../schema/analysis";
import { RuntimeSchema } from "../schema/runtime";
import type { Placed } from "../server/module";
import { Transport } from "../server/transport";

import type { EmbeddedFunctionManifest, EmbeddedFunctionManifestEntry } from "./bundle";
import { Contexts } from "./contexts";
import { Mount } from "./mount";
import { CONTRACT, LOCAL, type Project } from "./project";
import type { Analysis } from "../../../../docs/engineering/size.yaml";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";

const SOURCE_EXTENSION = /\.([mc]?)(?:tsx?|jsx?)$/;
const SETTLE = "_settle";
/**
 * {@link Analysis}: the module id of `_embedded/schema.ts`, which only a `schema.tsx`, `.mjs`,
 * `.cjs` or `.jsx` takes, since the CLI deploys no `schema.ts` or `schema.js`.
 */
const ANALYSIS = "schema";
/** The module of a keyring's appends and reads (docs/spec/sync/keys.yaml, Appended). */
const KEYRINGS = "keyrings";
/** The device-only module of the device's own keys (docs/spec/sync/keys.yaml, Unlocked). */
const KEYS = "keys";

/** What the generated contract names of one bundle: its manifest, device-only modules and hash. */
export interface GeneratedGraph {
  readonly manifest: EmbeddedFunctionManifest;
  /** Convex module IDs of the device-capable modules mapped to their source files. */
  readonly modules: Record<string, string>;
  /** Namespaced device-only module IDs mapped to their source files. */
  readonly localModules: Record<string, { file: string }>;
  readonly moduleGraphHash: string;
  /** The function references each device-capable module's import closure spells. */
  readonly reach: Readonly<Record<string, ReadonlyArray<readonly string[]>>>;
  /** The compiled device pack, once there is one: the public key a signed build's is signed with. */
  readonly pack?: { readonly key?: string };
}

/**
 * The checked-in modules the bundler generates for one bundle, beside the application entrypoint:
 * the Embedded contract, rendered from its manifest; each replicated function's transport, the
 * internal function a page of a query, or a device's record or nested call of a mutation, runs
 * (`Transport`), in a Convex module a module of them; and each such module's builders
 * (`Module`). The contract is also the application a Node or Bun worker imports: its schema, its
 * device-only modules and its module graph hash. The deployment bundles it too, so it names no
 * module a deployment would follow and runs nothing there: a device's functions come from its
 * pack.
 */
export class Generated {
  /**
   * {@link Guarded}: the index ranges each module's context adds to a call, as the build counts
   * them, by the module a deployment's reference names: none until {@link write} counts them.
   */
  #contexts: Readonly<Record<string, number>> = {};

  /** `node`: the `"use node"` modules, which Convex bundles for Node, not an isolate. */
  constructor(
    private readonly project: Pick<
      Project,
      | "analysis"
      | "buildersDir"
      | "buildersPath"
      | "convexDir"
      | "embeddedPath"
      | "generatedPath"
      | "localPath"
      | "schemaPath"
      | "transportDir"
    >,
    private readonly graph: GeneratedGraph,
    private readonly node: ReadonlySet<string> = new Set(),
  ) {}

  get path(): string {
    return this.project.generatedPath;
  }

  /**
   * The installed device pack's directory, which the generated contract's worker installs from:
   * the generated contract's path with its own extension.
   */
  get pack(): string {
    return this.path.replace(/\.[^./\\]+$/, ".pack");
  }

  /**
   * TypeScript source for the generated contract module.
   */
  render(): string {
    const { graph } = this;
    const localModules = Object.entries(graph.localModules)
      .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
      .map(([moduleId, { file }]) => `  ${key(moduleId)}: "${this.specifier(file)}",`)
      .join("\n");
    const stamped = this.#replicated().length > 0;
    const manifest = `${literal(graph.manifest)} as const`;
    return `${HEADER}
${
  stamped
    ? `import { stampManifest } from "@estifanos-sh/convex-embedded/internal/local";

import { analysis, contexts } from "${this.specifier(this.project.buildersPath(ANALYSIS))}";
`
    : ""
}import schema from "${this.specifier(this.project.schemaPath)}";

export { schema };

${
  stamped
    ? `const entries = ${manifest};

export const embeddedManifest = /* @__PURE__ */ stampManifest(entries, analysis, contexts);`
    : `export const embeddedManifest = ${manifest};`
}

export const moduleGraphHash = ${JSON.stringify(graph.moduleGraphHash)};

export const schemaHash = ${JSON.stringify(this.schemaHash)};
${
  graph.pack?.key === undefined
    ? ""
    : `
// The public key the device pack is signed with, which a Node or Bun worker installs it under.
export const packKey = ${JSON.stringify(graph.pack.key)};
`
}
// Device-only modules by their specifiers from this module, never as \`import()\`: a bundler
// follows a literal \`import()\` even where nothing calls it, and this module is in the
// deployment's bundle, where device-only code never goes.
export const localModules = {${localModules === "" ? "" : `\n${localModules}\n`}};
`;
  }

  local(): string {
    return `${HEADER}
import { defineLocal } from "@estifanos-sh/convex-embedded/internal/local";

import type schema from "${Generated.#specifier(this.project.localPath, this.project.schemaPath)}";

export const local: ReturnType<typeof defineLocal<typeof schema>> = defineLocal<typeof schema>();
`;
  }

  private get schemaHash(): string | undefined {
    return new RuntimeSchema(this.project.analysis.storeSchema).hash;
  }

  /** `file` as this module imports it: relative, and with the extension the build emits. */
  private specifier(file: string): string {
    return Generated.#specifier(this.project.generatedPath, file);
  }

  /**
   * {@link Analysis}: the analysis `_embedded/schema.ts` exports, in the shape the formatter leaves
   * it, which keeps a string on its key's line when the key is narrower than five columns.
   */
  static #analysis(this: void, analysis: SerializedAnalysis): string {
    const tables = Object.entries(analysis.tables)
      .map(([name, table]) => {
        const named = key(name);
        return `    ${named}:${named.length < 5 ? " " : "\n      "}${quoted(table)},\n`;
      })
      .join("");
    return `{\n  placements:\n    ${quoted(analysis.placements)},\n  tables: {\n${tables}  },\n}`;
  }

  /** `file` as the module at `from` imports it. */
  static #specifier(this: void, from: string, file: string): string {
    const relative = path
      .relative(path.dirname(from), file)
      .split(path.sep)
      .join("/")
      .replace(SOURCE_EXTENSION, ".$1js");
    return relative.startsWith(".") ? relative : `./${relative}`;
  }

  /**
   * TypeScript source of each transport module by its path: one a module of replicated queries and
   * mutations, exporting under each one's name the transport its deployment registration carries
   * (`docs/engineering/size.yaml`, Entry).
   */
  transports(): Map<string, string> {
    const sources = new Map<string, string>();
    for (const moduleId of this.#replicated()) {
      const file = this.graph.modules[moduleId];
      if (file === undefined) continue;
      const names = Object.entries(this.graph.manifest[moduleId] ?? {})
        .flatMap(([name, entry]) => (replicated(entry) ? [name] : []))
        .sort();
      const at = path.join(this.project.transportDir, `${moduleId}.ts`);
      const named = names.filter((name) => name !== "default");
      const call = `const $transports = new Transports($app, ${JSON.stringify(moduleId)}).register(`;
      const exported = [
        REUSE,
        `${call}${literal(names, 0, call.length + 1)});`,
        ...(named.length === 0 ? [] : [exports(named)]),
        ...(named.length === names.length ? [] : ["export default $transports.default;"]),
        ...(names.some((name) => this.graph.manifest[moduleId]?.[name]?.kind === "mutation")
          ? [`export const ${Transport.RUN} = Runs.of($app, ${JSON.stringify(moduleId)});`]
          : []),
      ];
      sources.set(
        at,
        `${HEADER}
import { Runs, Transports } from "@estifanos-sh/convex-embedded/internal/transport";

import * as $app from "${Generated.#specifier(at, file)}";

${exported.join("\n\n")}
`,
      );
    }
    return sources;
  }

  /**
   * TypeScript source of each replicated module's builders by its path: `replicated` and
   * `revisions` over the embedded component `mount` names, with a manifest of the module's own
   * functions and every function a reference its import closure spells can name (`placed`), so a
   * function added to another module leaves this module's bundle as it was. `convex/embedded.ts`
   * keeps the whole manifest, which a device's record or page names any function of. Beside them,
   * `_settle`, the schema's analysis every one of them reads ({@link Analysis}), and `keyrings`.
   */
  builders(mount: Mount): Map<string, string> {
    const sources = new Map<string, string>();
    const index = this.#index();
    const analysis = this.project.buildersPath(ANALYSIS);
    for (const moduleId of this.#replicated()) {
      const at = this.project.buildersPath(moduleId);
      const prefix = "  manifest: ";
      sources.set(
        at,
        `${HEADER}
import type { ReplicatedDataModel } from "@estifanos-sh/convex-embedded/schema";
import {
  Module,
  type MutationCtxOf,
  type QueryCtxOf,
} from "@estifanos-sh/convex-embedded/internal/replicated";

import { components } from "${mount.specifier(at)}";
import type schema from "${Generated.#specifier(at, this.project.schemaPath)}";
import { analysis, contexts } from "${Generated.#specifier(at, analysis)}";

export type DataModel = ReplicatedDataModel<typeof schema>;
export type QueryCtx = QueryCtxOf<typeof schema>;
export type MutationCtx = MutationCtxOf<typeof schema>;

export const { replicated, revisions } = new Module<typeof schema>({
  component: ${mount.reference},
  analysis,
  contexts,
${prefix}${literal(this.#placed(moduleId, index), 2, prefix.length)},
});
`,
      );
    }
    if (sources.size === 0) return sources;
    const settle = path.join(this.project.transportDir, `${SETTLE}.ts`);
    sources.set(
      settle,
      `${HEADER}
import { Settle } from "@estifanos-sh/convex-embedded/internal/settle";

import { components } from "${mount.specifier(settle)}";
import { analysis, contexts } from "${Generated.#specifier(settle, analysis)}";

${REUSE}

const settled = new Settle({
  component: ${mount.reference},
  analysis,
  contexts,
});

export const { run, fold, rows, driving, remint } = settled;
export const { checking, further } = settled.folds;
`,
    );
    const keyrings = this.project.buildersPath(KEYRINGS);
    sources.set(
      keyrings,
      `${HEADER}
import { Keyrings } from "@estifanos-sh/convex-embedded/internal/keyrings";

import { components } from "${mount.specifier(keyrings)}";

${REUSE}

const keyrings = new Keyrings(${mount.reference});

export const { append, entries, recipients, wrap, senders, find, join, escrow } = keyrings;
`,
    );
    sources.set(
      this.project.buildersPath(KEYS),
      `${HEADER}
import { makeFunctionReference } from "convex/server";

/**
 * The device's own keys, which the device alone answers: its state holds the account's link and
 * recovery codes, so never log it.
 */
export const state = makeFunctionReference<
  "query",
  Record<string, never>,
  {
    kind: "locked" | "unlocked";
    link: string | null;
    recovery: string | null;
    fingerprint: string;
    unverified: string[];
    request: string | null;
  }
>("_embedded/keys:state");

export const devices = makeFunctionReference<
  "query",
  Record<string, never>,
  Array<{ device: string; name: string; current: boolean }>
>("_embedded/keys:devices");

/**
 * Unlocks this device's keys with a code, a request, a fingerprint or an invite's text; an
 * invite's answers its audience row and the token that links the application's row to it.
 */
export const unlock = makeFunctionReference<
  "mutation",
  { value: string },
  { audience: string; token: string } | null
>("_embedded/keys:unlock");

export const remove = makeFunctionReference<"mutation", { device: string }, null>(
  "_embedded/keys:remove",
);

/**
 * Mints an invite to the audience row \`audience\`: the platform's share carries the link
 * \`<url>#<text>\`, and the token links the application's row to it.
 */
export const invite = makeFunctionReference<
  "mutation",
  { audience: string; url: string },
  { token: string }
>("_embedded/keys:invite");
`,
    );
    sources.set(analysis, this.#schema());
    return sources;
  }

  /**
   * `_embedded/schema.ts`: the schema's analysis ({@link Analysis}), and the contexts
   * ({@link Guarded}) every module's builders and the contract read, sorted by module.
   */
  #schema(): string {
    const contexts = Object.fromEntries(
      Object.entries(this.#contexts).sort(([left], [right]) =>
        left < right ? -1 : left > right ? 1 : 0,
      ),
    );
    return `${HEADER}
export const analysis = ${Generated.#analysis(encodeAnalysis(this.project.analysis))};

${CONTEXTS}${literal(contexts, 0, CONTEXTS.length)};
`;
  }

  /**
   * `fresh`, `_embedded/schema.ts` before the counts are, with the counts `file` holds where it
   * holds any, so the bundle counted is the one the counts are written into.
   */
  static async #carried(this: void, file: string, fresh: string): Promise<string> {
    let held: string;
    try {
      held = await readFile(file, "utf8");
    } catch (error) {
      if (error instanceof Error && "code" in error && error.code === "ENOENT") return fresh;
      throw error;
    }
    const at = held.indexOf(CONTEXTS);
    return at < 0 ? fresh : `${fresh.slice(0, fresh.indexOf(CONTEXTS))}${held.slice(at)}`;
  }

  /** The modules of replicated queries and mutations, each of which has a transport and builders. */
  #replicated(): string[] {
    const modules = Object.entries(this.graph.manifest).flatMap(([moduleId, registrations]) =>
      this.graph.modules[moduleId] !== undefined && Object.values(registrations).some(replicated)
        ? [moduleId]
        : [],
    );
    const taken = modules.find((moduleId) => moduleId.startsWith("transport/"));
    if (taken !== undefined) {
      throw new EmbeddedDefinitionError(
        `the replicated module ${taken} would generate its builders where the transports of every module live (${Transport.MODULE}): rename the folder transport`,
      );
    }
    if (modules.includes(ANALYSIS))
      throw new EmbeddedDefinitionError(
        `the replicated module ${ANALYSIS} would generate its builders where the schema's analysis lives: rename it`,
      );
    for (const reserved of [CONTRACT, LOCAL, KEYRINGS, KEYS])
      if (modules.includes(reserved))
        throw new EmbeddedDefinitionError(
          `the replicated module ${reserved} would generate its builders where the generated ${reserved} lives: rename it`,
        );
    if (modules.includes(SETTLE))
      throw new EmbeddedDefinitionError(
        `the replicated module ${SETTLE} would generate its transport where a field's settle lives (${Transport.MODULE}): rename it`,
      );
    return modules;
  }

  /**
   * Every manifest entry under each prefix of its path, its module id's segments then its name:
   * the entries a reference's path names, found in one lookup.
   */
  #index(): Map<string, Array<[string, string]>> {
    const index = new Map<string, Array<[string, string]>>();
    for (const [moduleId, registrations] of Object.entries(this.graph.manifest))
      for (const name of Object.keys(registrations)) {
        const segments = [...moduleId.split("/"), name];
        for (let length = 0; length <= segments.length; length++) {
          const prefix = segments.slice(0, length).join("/");
          const named = index.get(prefix);
          if (named === undefined) index.set(prefix, [[moduleId, name]]);
          else named.push([moduleId, name]);
        }
      }
    return index;
  }

  /**
   * The manifest `moduleId`'s builders carry: its own entries and every one a path its closure
   * spells names, in the manifest's order, each as `Placed` spells it. A path cut at a computed
   * segment names every function under it, and an empty one every function.
   */
  #placed(
    moduleId: string,
    index: ReadonlyMap<string, ReadonlyArray<readonly [string, string]>>,
  ): Record<string, Record<string, Placed>> {
    const named = new Set<string>();
    for (const name of Object.keys(this.graph.manifest[moduleId] ?? {}))
      named.add(`${moduleId}:${name}`);
    for (const spelled of this.graph.reach[moduleId] ?? [])
      for (const [module, name] of index.get(spelled.join("/")) ?? [])
        named.add(`${module}:${name}`);
    const placed: Record<string, Record<string, Placed>> = {};
    for (const [module, registrations] of Object.entries(this.graph.manifest))
      for (const [name, { kind, placement, visibility }] of Object.entries(registrations))
        if (named.has(`${module}:${name}`))
          (placed[module] ??= {})[name] =
            placement === "remote"
              ? `remote ${kind}`
              : kind === "action"
                ? "remote action"
                : visibility === "internal"
                  ? `internal ${kind}`
                  : kind;
    return placed;
  }

  /**
   * Replaces the checked-in modules atomically, leaving an already-current file untouched; the
   * transport and builders directories hold only the modules of this bundle's replicated
   * functions.
   *
   * @throws `EMBEDDED_DEFINITION` when a search index names a collaborative text and
   * `convex/embedded.ts` exports none of the functions that keep its versions; if a generated file
   * cannot be replaced.
   */
  async write(): Promise<void> {
    await Generated.#replace(this.path, this.render());
    await Generated.#replace(this.project.localPath, this.local());
    const replicated = this.#replicated();
    const mount = replicated.length === 0 ? undefined : await Mount.open(this.project.embeddedPath);
    const transports = this.transports();
    const builders = mount === undefined ? new Map<string, string>() : this.builders(mount);
    // The counts are a literal in `_embedded/schema.ts`, which imports nothing, so the bundle they
    // are counted from is the one written with them: the counts it held stand until counted again.
    const counted = this.project.buildersPath(ANALYSIS);
    for (const [file, source] of [...transports, ...builders])
      await Generated.#replace(
        file,
        file === counted ? await Generated.#carried(file, source) : source,
      );
    if (mount !== undefined) {
      const { convexDir, transportDir } = this.project;
      this.#contexts = (await Contexts.open(convexDir, transportDir, this.node)).deployed(
        Transport.MODULE,
        mount.name,
      );
      await Generated.#replace(counted, this.#schema());
    }
    for (const dir of [this.project.transportDir, this.project.buildersDir])
      for (const file of await Generated.#files(dir))
        if (!this.#kept(file, transports, builders)) await rm(file, { force: true });
  }

  #kept(file: string, ...written: Array<ReadonlyMap<string, string>>): boolean {
    return (
      file === this.path ||
      file === this.project.localPath ||
      path.relative(this.pack, file).split(path.sep)[0] !== ".." ||
      written.some((files) => files.has(file))
    );
  }

  /** Every file under `dir`; a missing directory holds none. */
  static async #files(this: void, dir: string): Promise<string[]> {
    try {
      const entries = await readdir(dir, { recursive: true, withFileTypes: true });
      return entries
        .filter((entry) => entry.isFile())
        .map((entry) => path.join(entry.parentPath, entry.name));
    } catch (error) {
      if (error instanceof Error && "code" in error && error.code === "ENOENT") return [];
      throw error;
    }
  }

  static async #replace(this: void, file: string, source: string): Promise<void> {
    await mkdir(path.dirname(file), { recursive: true });
    try {
      if ((await readFile(file, "utf8")) === source) return;
    } catch (error) {
      if (!(error instanceof Error && "code" in error && error.code === "ENOENT")) throw error;
    }
    const temporary = `${file}.${process.pid}.tmp`;
    await writeFile(temporary, source, "utf8");
    await rename(temporary, file);
  }
}

const PRINT_WIDTH = 100;

const HEADER = `/* eslint-disable */
// Generated by @estifanos-sh/convex-embedded. Do not edit.
`;

/** How `_embedded/schema.ts` opens the build's counts of each module's context. */
const CONTEXTS = "export const contexts: Readonly<Record<string, number>> = ";

/** docs/engineering/shape.yaml, State: a module Convex registers functions from keeps its evaluated context. */
const REUSE = "export const experimental_reuseContext = true;";

/** Whether `entry` is a replicated query or mutation, which has a transport. */
function replicated({ kind, placement }: EmbeddedFunctionManifestEntry): boolean {
  return placement === "replicated" && (kind === "query" || kind === "mutation");
}

/**
 * The declaration exporting each of `names` from `$transports`, in the shape the formatter leaves
 * it: on one line when it fits, else broken after `=` when its pattern fits a line, else one name
 * a line.
 */
function exports(names: readonly string[]): string {
  const pattern = `export const { ${names.join(", ")} } =`;
  if (pattern.length + " $transports;".length <= PRINT_WIDTH) return `${pattern} $transports;`;
  if (pattern.length <= PRINT_WIDTH) return `${pattern}\n  $transports;`;
  return `export const {\n${names.map((name) => `  ${name},`).join("\n")}\n} = $transports;`;
}

/**
 * `text` as a string literal in the quotes the formatter leaves it in: double, unless it holds
 * more double quotes than single ones.
 */
function quoted(text: string): string {
  const doubled = JSON.stringify(text);
  if (text.split('"').length <= text.split("'").length) return doubled;
  return `'${doubled.slice(1, -1).replaceAll('\\"', '"').replaceAll("'", "\\'")}'`;
}

function key(value: string): string {
  return /^[$A-Z_a-z][$\w]*$/.test(value) ? value : JSON.stringify(value);
}

/**
 * The manifest as a TypeScript literal in the shape the formatter leaves it: an object or array of
 * primitives on one line when it fits the print width from `column`, else one entry a line, so
 * the checked-in module is stable under `vp check --fix`.
 */
function literal(value: unknown, indentation = 0, column = indentation): string {
  if (Array.isArray(value)) {
    if (value.length === 0) return "[]";
    const nested = indentation + 2;
    if (value.every((entry) => entry === null || typeof entry !== "object")) {
      const inline = `[${value.map((entry) => literal(entry)).join(", ")}]`;
      if (column + inline.length + 1 <= PRINT_WIDTH) return inline;
    }
    return `[\n${value
      .map((entry) => `${" ".repeat(nested)}${literal(entry, nested)},`)
      .join("\n")}\n${" ".repeat(indentation)}]`;
  }
  if (value !== null && typeof value === "object") {
    const entries = Object.entries(value);
    if (entries.length === 0) return "{}";
    if (entries.every(([, entry]) => entry === null || typeof entry !== "object")) {
      const inline = `{ ${entries.map(([name, entry]) => `${key(name)}: ${literal(entry)}`).join(", ")} }`;
      if (column + inline.length + 1 <= PRINT_WIDTH) return inline;
    }
    const nested = indentation + 2;
    return `{\n${entries
      .map(([key, entry]) => {
        const name = /^[$A-Z_a-z][$\w]*$/.test(key) ? key : JSON.stringify(key);
        const prefix = `${" ".repeat(nested)}${name}: `;
        return `${prefix}${literal(entry, nested, prefix.length)},`;
      })
      .join("\n")}\n${" ".repeat(indentation)}}`;
  }
  return JSON.stringify(value) ?? "null";
}
