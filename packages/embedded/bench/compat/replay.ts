// The gate's V8 half for an application's own functions (`packages/embedded/bench/compat/gate.ts`): the
// application's device output runs in QuickJS-ng through the bench binary, against the stub core, each
// step recording every port call and its answer; then the same modules run in Node's V8, each
// port call answered with the answer QuickJS-ng's run got, and checked to be the same call. A
// step passes when both engines make the same calls and answer the same value. What the engine
// computes natively for the shim (its clock, its seeded generator, the run's kind) is given to
// V8 as the engine gives it to QuickJS-ng; any other native is absent here, and a step that
// reaches one fails with that said.
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

import { runnerImport } from "vite-plus";

import { build, type Plugin } from "esbuild";

import { compile, icu } from "./gate.ts";

// The bundler imports the package's modules without extensions, which Vite resolves and Node's
// type stripping does not.
const { Device } = (
  await runnerImport<typeof import("../../src/bundler/device.ts")>(
    join(import.meta.dirname, "../../src/bundler/device.ts"),
    { configFile: false, logLevel: "silent" },
  )
).module;

type Kind = "query" | "mutation" | "action";

/** One call of a scenario: a function, its kind, and its arguments, from the answers before it. */
export interface Step {
  name: string;
  kind: Kind;
  args: (answers: unknown[]) => unknown;
}

export interface Application {
  /** A name for the application's rows. */
  name: string;
  /** The base directory of its modules. */
  dir: string;
  /** Its device modules: module id to file. */
  modules: Record<string, string>;
  /** Its schema file, whose indexes the stub core serves. */
  schema: string;
  /** Indexes of tables its schema module does not export (a device-only schema's). */
  indexes: Record<string, string[]>;
  plugins: Plugin[];
}

export interface Paths {
  root: string;
  target: string;
  pack: string;
  bench: string;
}

interface Traced {
  verb: string;
  op: number;
  argument: unknown;
  answer: { value?: unknown; error?: string };
}

/** A step's verdict: both engines' answers, and the first port call they disagreed on. */
export interface Verdict {
  name: string;
  quickjs: string;
  v8: string;
  diverged?: string;
}

const decodeText = (value: unknown): string => (typeof value === "string" ? value : "");
const record = (value: unknown): Record<string, unknown> | undefined =>
  typeof value === "object" && value !== null && !Array.isArray(value)
    ? Object.fromEntries(Object.entries(value))
    : undefined;

const canonical = (value: unknown): string =>
  JSON.stringify(value, (_key, inner: unknown) => {
    const fields = record(inner);
    if (fields === undefined) return inner;
    return Object.fromEntries(
      Object.entries(fields).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)),
    );
  });

/** The application's indexes, as its schema module exports them. */
const indexes = async (paths: Paths, schema: string): Promise<Record<string, string[]>> => {
  const out = join(paths.target, "compat/schema.mjs");
  await build({
    entryPoints: [schema],
    bundle: true,
    format: "esm",
    platform: "node",
    outfile: out,
    logLevel: "warning",
  });
  const module: Record<string, unknown> = await import(pathToFileURL(out).href);
  const exported: unknown =
    typeof module.default === "object" && module.default !== null
      ? Reflect.apply(Reflect.get(module.default, "export"), module.default, [])
      : "{}";
  const found: Record<string, string[]> = {};
  const tables = record(JSON.parse(String(exported)))?.tables;
  for (const table of Array.isArray(tables) ? tables : []) {
    const fields = record(table) ?? {};
    for (const index of Array.isArray(fields.indexes) ? fields.indexes : []) {
      const descriptor = record(index) ?? {};
      found[`${String(fields.tableName)}.${String(descriptor.indexDescriptor)}`] = Array.isArray(
        descriptor.fields,
      )
        ? descriptor.fields.map(String)
        : [];
    }
  }
  return found;
};

/** Runs `steps` in both engines and answers each step's verdict. */
export const replay = async (
  paths: Paths,
  application: Application,
  steps: Step[],
): Promise<Verdict[]> => {
  const out = join(paths.target, "compat", application.name);
  const js = join(out, "js");
  mkdirSync(out, { recursive: true });
  await new Device(
    join(paths.root, "packages/embedded/src/runtime/root.ts"),
    application.dir,
    application.modules,
    application.plugins,
  ).write(js);
  const packed = compile(paths, js, join(out, "device.pack"));

  // QuickJS-ng: each step through the bench binary's gate mode, its port calls traced.
  const child = spawn(paths.bench, ["gate", packed, icu(paths)], {
    stdio: ["pipe", "pipe", "inherit"],
  });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const declared = { ...(await indexes(paths, application.schema)), ...application.indexes };
  child.stdin.write(`${JSON.stringify({ indexes: declared })}\n`);
  const runs: Array<{ args: unknown; settled: Record<string, unknown>; trace: Traced[] }> = [];
  const answers: unknown[] = [];
  try {
    for (const step of steps) {
      const args = step.args(answers);
      child.stdin.write(
        `${JSON.stringify({ run: { name: step.name, kind: step.kind, args, trace: true } })}\n`,
      );
      const next = await lines.next();
      if (next.done === true) throw new Error(`the bench gate ended during ${step.name}`);
      const settled = record(record(JSON.parse(next.value))?.settled) ?? {};
      const trace = Array.isArray(settled.trace) ? settled.trace.map(traced) : [];
      runs.push({ args, settled, trace });
      answers.push(settled.outcome === "returned" ? settled.value : undefined);
    }
  } finally {
    child.stdin.end();
  }

  // V8: the same modules in Node, in a process of its own (the shim replaces its globals), each
  // port call answered from QuickJS-ng's trace.
  const file = join(out, "runs.json");
  writeFileSync(
    file,
    JSON.stringify(
      runs.map((recorded, at) => ({ ...recorded, name: steps[at]?.name, kind: steps[at]?.kind })),
    ),
  );
  const answered: unknown = JSON.parse(
    execFileSync(process.execPath, [join(import.meta.dirname, "v8.ts"), js, file], {
      encoding: "utf8",
      maxBuffer: 1 << 28,
      stdio: ["ignore", "pipe", "inherit"],
    }),
  );
  const v8 = Array.isArray(answered) ? answered.map((item) => record(item) ?? {}) : [];
  return runs.map((recorded, at) => {
    const settled = recorded.settled;
    const quickjs = canonical(
      settled.outcome === "returned"
        ? { value: settled.value }
        : { error: `${decodeText(settled.name)}: ${decodeText(settled.message)}` },
    );
    const replayed = v8[at] ?? {};
    return {
      name: steps[at]?.name ?? "",
      quickjs,
      v8: decodeText(replayed.answer),
      ...(typeof replayed.diverged === "string" ? { diverged: replayed.diverged } : {}),
    };
  });
};

const traced = (value: unknown): Traced => {
  const fields = record(value) ?? {};
  return {
    verb: String(fields.verb),
    op: Number(fields.op),
    argument: fields.argument,
    answer: record(fields.answer) ?? {},
  };
};
