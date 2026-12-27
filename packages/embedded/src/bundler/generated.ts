import { compare } from "../lib/compare";
import { mkdir, readFile, readdir, rename, rm, writeFile } from "node:fs/promises";
import path from "node:path";

import { EmbeddedDefinitionError } from "../lib/error";
import { encodeAnalysis, type SerializedAnalysis } from "../schema/analysis";
import { RuntimeSchema } from "../schema/runtime";
import type { Placed } from "../server/mounted";
import { Transport } from "../server/transport";

import type { EmbeddedFunctionManifest, EmbeddedFunctionManifestEntry } from "./bundle";
import { Contexts } from "./contexts";
import { Mount } from "./mount";
import { CONTRACT, LOCAL, type Project } from "./project";
import type { Analysis, Deployment } from "../../../../docs/engineering/size.yaml";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type {
  Compiled,
  Counted,
  Evaluated,
  Hashed,
  Mounted,
  Spelled,
  Written,
} from "../../../../docs/spec/runtime/bundler.yaml";
import type { State } from "../../../../docs/engineering/shape.yaml";
import type { Trusted } from "../../../../docs/spec/runtime/pack/signature.yaml";
import type { Appended, Unlocked } from "../../../../docs/spec/sync/keys.yaml";

const SOURCE_EXTENSION = /\.([mc]?)(?:tsx?|jsx?)$/;
const SETTLE = "_settle";
/** {@link Written} */
const WRITER = "writer";
/** {@link Written} {@link Analysis} */
const ANALYSIS = "schema";
/** {@link Appended} */
const KEYRINGS = "keyrings";
/** {@link Unlocked} */
const KEYS = "keys";
/** {@link Written} */
const PULLS = {
  identity: ["identity: read"],
  wire: ["contract: read"],
  lookup: ["lookup: read"],
  peers: ["status", "markers", "directory", "homes"],
} as const;

/** {@link Written} {@link Hashed} */
export interface GeneratedGraph {
  readonly manifest: EmbeddedFunctionManifest;
  /** {@link Written} */
  readonly modules: Record<string, string>;
  /** {@link Written} */
  readonly localModules: Record<string, { file: string }>;
  readonly moduleGraphHash: string;
  /** {@link Written} */
  readonly kept: ReadonlyMap<string, string>;
  /** {@link Spelled} */
  readonly reach: Readonly<Record<string, ReadonlyArray<readonly string[]>>>;
}

/** {@link Written} {@link Deployment} */
export class Generated {
  /** {@link Counted} {@link Guarded} */
  #contexts: Readonly<Record<string, number>> = {};

  /** {@link Evaluated} */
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
      | "readDir"
    >,
    private readonly graph: GeneratedGraph,
    private readonly node: ReadonlySet<string> = new Set(),
  ) {}

  /** {@link Written} */
  static reusing(this: void, source: string, exports: readonly string[]): string | undefined {
    return exports.includes(REUSED) ? undefined : `${source.replace(/\n*$/, "")}\n\n${REUSE}\n`;
  }

  get path(): string {
    return this.project.generatedPath;
  }

  /** {@link Compiled} */
  get pack(): string {
    return this.path.replace(/\.[^./\\]+$/, ".pack");
  }

  /** {@link Compiled} {@link Trusted} */
  get key(): string {
    return this.path.replace(/\.[^./\\]+$/, ".key");
  }

  /** {@link Written} */
  render(): string {
    const { graph } = this;
    const localModules = Object.entries(graph.localModules)
      .sort(([left], [right]) => compare(left, right))
      .map(([moduleId, { file }]) => `  ${key(moduleId)}: "${this.specifier(file)}",`)
      .join("\n");
    const stamped = this.#replicated().length > 0;
    // docs/spec/mutations/replay.yaml, Manifest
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

  /** {@link Written} */
  private specifier(file: string): string {
    return Generated.#specifier(this.project.generatedPath, file);
  }

  /** {@link Written} {@link Analysis} */
  static #analysis(this: void, analysis: SerializedAnalysis): string {
    const tables = Object.entries(analysis.tables)
      .map(([name, table]) => {
        const named = key(name);
        return `    ${named}:${named.length < 5 ? " " : "\n      "}${quoted(table)},\n`;
      })
      .join("");
    return `{\n  placements:\n    ${quoted(analysis.placements)},\n  tables: {\n${tables}  },\n}`;
  }

  /** {@link Written} */
  static #specifier(this: void, from: string, file: string): string {
    const relative = path
      .relative(path.dirname(from), file)
      .split(path.sep)
      .join("/")
      .replace(SOURCE_EXTENSION, ".$1js");
    return relative.startsWith(".") ? relative : `./${relative}`;
  }

  /** {@link Written} docs/engineering/size.yaml, Deployment */
  transports(): Map<string, string> {
    const sources = new Map<string, string>();
    for (const moduleId of this.#replicated()) {
      const file = this.graph.modules[moduleId];
      if (file === undefined) continue;
      const entries = Object.entries(this.graph.manifest[moduleId] ?? {});
      const names = entries.flatMap(([name, entry]) => (replicated(entry) ? [name] : [])).sort();
      if (names.length > 0) sources.set(...this.#transport(moduleId, file, names));
      const writes = Generated.#public(entries, "mutation");
      if (writes.length > 0) sources.set(...this.#writes(moduleId, file, writes));
      const reads = Generated.#public(entries, "query");
      if (reads.length > 0) sources.set(...this.#reads(moduleId, file, reads));
    }
    return sources;
  }

  /** {@link Written} */
  static #public(
    this: void,
    entries: readonly (readonly [string, EmbeddedFunctionManifestEntry])[],
    kind: "mutation" | "query",
  ): string[] {
    return entries
      .flatMap(([name, entry]) =>
        replicated(entry) && entry.kind === kind && entry.visibility === "public" ? [name] : [],
      )
      .sort();
  }

  /** {@link Written} */
  #transport(moduleId: string, file: string, names: readonly string[]): [string, string] {
    const at = path.join(this.project.transportDir, `${moduleId}.ts`);
    return Generated.#module(at, moduleId, file, names, "transports", "register");
  }

  /** {@link Written} docs/spec/sync/pages.yaml, Transport, Priced */
  #reads(moduleId: string, file: string, names: readonly string[]): [string, string] {
    const at = path.join(this.project.readDir, `${moduleId}.ts`);
    return Generated.#module(at, moduleId, file, names, "reads", "reads");
  }

  /** {@link Written} docs/spec/mutations/replay.yaml, Transport */
  #writes(moduleId: string, file: string, names: readonly string[]): [string, string] {
    const at = path.join(this.project.convexDir, Transport.WRITES, `${moduleId}.ts`);
    return Generated.#module(at, moduleId, file, names, "writes", "writes");
  }

  /** {@link Written} */
  static #module(
    this: void,
    at: string,
    moduleId: string,
    file: string,
    names: readonly string[],
    local: "transports" | "reads" | "writes",
    method: "register" | "reads" | "writes",
  ): [string, string] {
    const named = names.filter((name) => name !== "default");
    const call = `const $${local} = new Transports($app, ${JSON.stringify(moduleId)}).${method}(`;
    const exported = [
      REUSE,
      `${call}${literal(names, 0, call.length + 1)});`,
      ...(named.length === 0 ? [] : [exports(named, `$${local}`)]),
      ...(named.length === names.length ? [] : [`export default $${local}.default;`]),
    ];
    return [
      at,
      `${HEADER}
import { Transports } from "@estifanos-sh/convex-embedded/internal/transport";

import * as $app from "${Generated.#specifier(at, file)}";

${exported.join("\n\n")}
`,
    ];
  }

  /** {@link Spelled} {@link Mounted} {@link Analysis} */
  builders(mount: Mount): Map<string, string> {
    const sources = new Map<string, string>();
    const index = this.#index();
    const analysis = this.project.buildersPath(ANALYSIS);
    for (const moduleId of this.#replicated()) {
      const at = this.project.buildersPath(moduleId);
      const prefix = "  manifest: ";
      // docs/spec/runtime/bundler.yaml, Written
      const queries = Object.values(this.graph.manifest[moduleId] ?? {}).every(
        ({ kind }) => kind === "query",
      );
      sources.set(
        at,
        `${HEADER}
import type { ReplicatedDataModel } from "@estifanos-sh/convex-embedded/schema";
import {
  Module,
  type MutationCtxOf,
  type QueryCtxOf,
} from "@estifanos-sh/convex-embedded/internal/${queries ? "queried" : "replicated"}";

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
    const generated = sources.size;
    for (const [name, taken] of Object.entries(PULLS)) {
      const at = this.project.buildersPath(name);
      sources.set(
        at,
        `${HEADER}
import { Pull } from "@estifanos-sh/convex-embedded/internal/pull";

import { components } from "${mount.specifier(at)}";

${REUSE}

export const { ${taken.join(", ")} } = new Pull(${mount.reference});
`,
      );
    }
    if (generated === 0) return sources;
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

export const { rows, remint, loads } = settled;
`,
    );
    const writer = this.project.buildersPath(WRITER);
    sources.set(
      writer,
      `${HEADER}
import { Writers } from "@estifanos-sh/convex-embedded/internal/transport";

import { components } from "${mount.specifier(writer)}";
import { analysis, contexts } from "${Generated.#specifier(writer, analysis)}";

${REUSE}

const writers = new Writers({
  component: ${mount.reference},
  analysis,
  contexts,
});

export const { ask } = writers;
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

export const { append, join, reads } = keyrings;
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
    unverified: Array<{ user: string; kind: "unpinned" | "changed" }>;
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
 * \`<url>#<text>\`, answered beside the token that links the application's row to it.
 */
export const invite = makeFunctionReference<
  "mutation",
  { audience: string; url: string },
  { token: string; link: string }
>("_embedded/keys:invite");
`,
    );
    sources.set(analysis, this.#schema());
    return sources;
  }

  /** {@link Counted} {@link Analysis} */
  #schema(): string {
    const contexts = Object.fromEntries(
      Object.entries(this.#contexts).sort(([left], [right]) => compare(left, right)),
    );
    return `${HEADER}
export const analysis = ${Generated.#analysis(encodeAnalysis(this.project.analysis))};

${CONTEXTS}${literal(contexts, 0, CONTEXTS.length)};
`;
  }

  /** {@link Counted} */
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

  /** {@link Written} */
  #replicated(): string[] {
    const modules = Object.entries(this.graph.manifest).flatMap(([moduleId, registrations]) =>
      this.graph.modules[moduleId] !== undefined && Object.values(registrations).some(replicated)
        ? [moduleId]
        : [],
    );
    for (const [folder, dir] of [
      ["transport", Transport.MODULE],
      ["read", Transport.READS],
      ["write", Transport.WRITES],
    ]) {
      const taken = modules.find((moduleId) => moduleId.startsWith(`${folder}/`));
      if (taken !== undefined)
        throw new EmbeddedDefinitionError(
          `the replicated module ${taken} would generate its builders where the ${folder}s of every module live (${dir}): rename the folder ${folder}`,
        );
    }
    if (modules.includes(ANALYSIS))
      throw new EmbeddedDefinitionError(
        `the replicated module ${ANALYSIS} would generate its builders where the schema's analysis lives: rename it`,
      );
    for (const reserved of [CONTRACT, LOCAL, KEYRINGS, KEYS, WRITER, ...Object.keys(PULLS)])
      if (modules.includes(reserved))
        throw new EmbeddedDefinitionError(
          `the replicated module ${reserved} would generate its builders where the generated ${reserved} lives: rename it`,
        );
    if (modules.includes(SETTLE))
      throw new EmbeddedDefinitionError(
        `the replicated module ${SETTLE} would generate its transport where the generated ${SETTLE} lives (${Transport.MODULE}): rename it`,
      );
    return modules;
  }

  /** {@link Spelled} */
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

  /** {@link Spelled} */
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

  /** {@link Written} */
  async write(): Promise<void> {
    const replicated = this.#replicated();
    const mount = replicated.length === 0 ? undefined : await Mount.open(this.project.embeddedPath);
    const named = new Map([
      [this.path, this.render()],
      [this.project.localPath, this.local()],
      ...this.transports(),
      ...(mount === undefined ? [] : this.builders(mount)),
      ...this.graph.kept,
    ]);
    for (const file of await Generated.#files(this.project.buildersDir))
      if (
        !named.has(file) &&
        file !== this.key &&
        path.relative(this.pack, file).split(path.sep)[0] === ".."
      )
        await rm(file, { force: true });
    // docs/spec/runtime/bundler.yaml, Counted
    const counted = this.project.buildersPath(ANALYSIS);
    for (const [file, source] of named)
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
  }

  /** {@link Written} */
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

/** {@link Counted} */
const CONTEXTS = "export const contexts: Readonly<Record<string, number>> = ";

/** {@link State} */
/** {@link State} */
const REUSED = "experimental_reuseContext";
/** {@link State} */
const REUSE = `export const ${REUSED} = true;`;

/** {@link Written} */
function replicated({ kind, placement }: EmbeddedFunctionManifestEntry): boolean {
  return placement === "replicated" && (kind === "query" || kind === "mutation");
}

/** {@link Written} */
function exports(names: readonly string[], from: string): string {
  const pattern = `export const { ${names.join(", ")} } =`;
  if (pattern.length + ` ${from};`.length <= PRINT_WIDTH) return `${pattern} ${from};`;
  if (pattern.length <= PRINT_WIDTH) return `${pattern}\n  ${from};`;
  return `export const {\n${names.map((name) => `  ${name},`).join("\n")}\n} = ${from};`;
}

/** {@link Written} */
function quoted(text: string): string {
  const doubled = JSON.stringify(text);
  if (text.split('"').length <= text.split("'").length) return doubled;
  return `'${doubled.slice(1, -1).replaceAll('\\"', '"').replaceAll("'", "\\'")}'`;
}

function key(value: string): string {
  return /^[$A-Z_a-z][$\w]*$/.test(value) ? value : JSON.stringify(value);
}

/** {@link Written} */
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
