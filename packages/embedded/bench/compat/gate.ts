// The compatibility gate (`node tools/build.ts runtime --gate`): every function of the
// gate application (`crates/runtime/gate/convex`) runs twice, once in Convex's own runtime, a
// private local backend (`tools/backend.ts`), and once in QuickJS-ng through the device pack
// (the bundler's device output over `src/runtime`, compiled by `pack`) against the bench gate's stub
// core (`bench/gate/src/gate.rs`, `bench-gate gate`). A row is its function's answer, logged lines
// included; it passes when both runtimes give the same one. Convex is the specification: a row
// that differs fails the gate, unless `oracle/reds/` lists it (side `compat`).
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { join, relative } from "node:path";
import { pathToFileURL } from "node:url";

import { runnerImport } from "vite-plus";

import { Backend } from "../../../../tools/backend.ts";
import { Reds } from "../oracle/reds.ts";
import type { Unbound } from "../../../../docs/spec/runtime/limits/local.yaml";
import type { Rethrown } from "../../../../docs/spec/errors/codes.yaml";
import type { Split } from "../../../../docs/spec/queries/pagination.yaml";
import type { Spelled } from "../../../../docs/spec/storage/ids.md";

// The bundler imports the package's modules without extensions, which Vite resolves and Node's
// type stripping does not.
const { Device } = (
  await runnerImport<typeof import("../../src/bundler/device.ts")>(
    join(import.meta.dirname, "../../src/bundler/device.ts"),
    { configFile: false, logLevel: "silent" },
  )
).module;
const { TableNumber } = (
  await runnerImport<typeof import("../../src/lib/table.ts")>(
    join(import.meta.dirname, "../../src/lib/table.ts"),
    { configFile: false, logLevel: "silent" },
  )
).module;

type Kind = "query" | "mutation" | "action";
type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

export interface Row {
  name: string;
  kind: Kind;
}

/** A function's answer as the gate compares it: its value, or its failure's text, and its logs. */
export interface Answer {
  value?: Json;
  error?: string;
  logs: string[];
}

export interface Paths {
  root: string;
  /** The functions directory whose functions are the rows; the gate application's by default. */
  app?: string;
  target: string;
  /** The pack compiler. */
  pack: string;
  /** The gate runner (`bench-gate`), whose `gate` measure runs a function through the engine. */
  bench: string;
  /** Run each row in the product's core through the Node host instead of the bench gate. */
  core?: boolean;
}

const GATE = "crates/runtime/gate/convex";
/** The wall clock the bench gate runs at, and opened its engine at (`bench/gate/src/gate.rs`, `WALL_MS`, `OPENED_MS`). */
const WALL = 1_792_238_400_000;
const OPENED = WALL - 1234.5;
/**
 * Rows the bench gate runs at their own wall clock (docs/spec/runtime/engine.yaml, Clock): one
 * whose wall and monotonic times since the open differ, and one before the open.
 */
const WALLS = new Map([
  ["performance:fromOrigin", WALL + 2000],
  ["performance:rewound", OPENED - 1000],
]);
/** The modules whose contexts the core requires a pack to count (docs/spec/runtime/dispatch.yaml, Registered). */
const PUSHED = [
  "_component/embedded/fields",
  "embedded:push",
  "_component/embedded/chunks",
  "_settle",
];
/** Modules the gate measures with rather than compares (the engine bench's functions). */
const UNCOMPARED = new Set(["bench", "armed", "hoard"]);
/**
 * Rows with no device answer to compare: they draw or derive secrets inside an action, which the
 * deployment alone runs, bound a local function's transaction, which the device's meter never
 * does ({@link Unbound}), or ask the deployment's own ids ({@link NUMBERED}).
 */
const DEPLOYMENT_ONLY =
  /(?:InAction|^crypto_secret:generate(?:Secret|Wrapping)|^database:nestedBound|^database:numbered)$/;
/** The row asking Convex for a table's number as the replicated server does ({@link Spelled}). */
const NUMBERED: Row = { name: "database:numbered", kind: "mutation" };
/**
 * Rows whose answer the core decides after the handler returns (docs/spec/runtime/kernel.yaml,
 * Bounded), which the engine over the stub core never sees: they run under `--core` alone.
 */
const CORE_ONLY = /^runtime:returns(?:Long|Large)/;
/**
 * Rows with no answer of the core's to compare: a plain action, which the deployment alone runs
 * (docs/spec/runtime/handlers.yaml, Action), and a replicated page's `splitCursor`, its copy's
 * ({@link Split}), which no deployment lands here. The engine over the stub core answers both.
 */
const engineOnly = (row: Row): boolean =>
  row.kind === "action" || row.name === "database:pageAfter";
/** The row whose uncaught refusal keeps the device's code beside Convex's words ({@link Rethrown}). */
const CODED = { name: "error:signedUncaught", code: "EMBEDDED_INVALID_ARGUMENT" };
/** Convex's text for a run past its memory (docs/spec/runtime/engine.yaml, Memory). */
const MEMORY = "JavaScript execution ran out of memory (maximum memory usage: 64 MB)";
/** Convex's text for a handler whose promise nothing can settle (the engine's `NEVER`). */
const NEVER = "Returned promise will never resolve";

const decodeText = (value: unknown): string => (typeof value === "string" ? value : "");
const record = (value: unknown): Record<string, unknown> | undefined =>
  typeof value === "object" && value !== null && !Array.isArray(value)
    ? Object.fromEntries(Object.entries(value))
    : undefined;

/** `value` as canonical JSON: object keys sorted, so field order never decides a row. */
const canonical = (value: unknown): string =>
  JSON.stringify(value, (_key, inner: unknown) => {
    const fields = record(inner);
    if (fields === undefined) return inner;
    return Object.fromEntries(
      Object.entries(fields).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)),
    );
  });

/** The function modules under `dir`, as Convex's CLI selects them: module id to source file. */
export const modules = (dir: string): Record<string, string> => {
  const out: Record<string, string> = {};
  const walk = (at: string): void => {
    for (const entry of readdirSync(at, { withFileTypes: true })) {
      const path = join(at, entry.name);
      if (entry.isDirectory()) {
        if (entry.name !== "_generated") walk(path);
      } else if (
        /\.(ts|js|mjs|cjs|tsx|mts|cts|jsx)$/.test(entry.name) &&
        !entry.name.endsWith(".d.ts") &&
        !/^schema\.(ts|js)$/.test(entry.name) &&
        (entry.name.match(/\./g) ?? []).length === 1
      ) {
        out[relative(dir, path).replace(/\.[^.]+$/, "")] = path;
      }
    }
  };
  walk(dir);
  return out;
};

/**
 * The rows: every query, mutation and action the compared modules export, in module order, read
 * from the device output's bundled modules (`js/app/<id>.js`), which Node imports as plain
 * JavaScript whatever TypeScript their sources use.
 */
export const rows = async (sources: Record<string, string>, js: string): Promise<Row[]> => {
  const out: Row[] = [];
  for (const id of Object.keys(sources).sort()) {
    if (UNCOMPARED.has(id)) continue;
    const exports: Record<string, unknown> = await import(
      pathToFileURL(join(js, "app", `${id}.js`)).href
    );
    for (const [name, value] of Object.entries(exports)) {
      if (typeof value !== "function") continue;
      const kind = Reflect.get(value, "isQuery")
        ? "query"
        : Reflect.get(value, "isMutation")
          ? "mutation"
          : Reflect.get(value, "isAction")
            ? "action"
            : undefined;
      if (kind !== undefined) out.push({ name: name === "default" ? id : `${id}:${name}`, kind });
    }
  }
  return out;
};

/** Where the device output's modules are written. */
export const output = (paths: Paths): string => join(paths.target, "runtime/gate/js");

/** The ICU data `build.ts` placed, which the gate's packs name and the bench gate maps. */
export const icu = (paths: Pick<Paths, "target">): string =>
  join(paths.target, "runtime/gate/icu.dat");

/**
 * The device output `js` compiled by `pack` into the installed pack `packed`, naming the ICU data
 * `build.ts` placed: the path of its manifest. Its hashes and store schema are none, which no row
 * reads.
 */
export const compile = (
  paths: Pick<Paths, "pack" | "target">,
  js: string,
  packed: string,
  schema: Uint8Array = new Uint8Array(),
): string => {
  const store = `${packed}.schema`;
  writeFileSync(store, schema);
  const none = "0".repeat(64);
  execFileSync(paths.pack, [packed, "entry.js", js, icu(paths), none, none, store], {
    stdio: "inherit",
  });
  return join(packed, "manifest");
};

/** The device pack of the gate application, built by the bundler's device output and `pack`. */
export const pack = async (
  paths: Paths,
  sources: Record<string, string>,
  schema?: Uint8Array,
): Promise<string> => {
  const out = join(paths.target, "runtime/gate");
  const js = output(paths);
  mkdirSync(out, { recursive: true });
  // A gate module exports no `experimental_reuseContext`, so Convex keeps no context of it to
  // add to a call: its loads dedupe in the transaction (docs/spec/runtime/limits/transactions.yaml, Guarded).
  // The gate application pushes nothing, so the modules a push runs count none either.
  const contexts = Object.fromEntries(
    [...Object.keys(sources), ...PUSHED].map((module) => [module, 0]),
  );
  await new Device(
    join(paths.root, "packages/embedded/src/runtime/root.ts"),
    paths.app ?? join(paths.root, GATE),
    sources,
    [],
    { functions: {}, contexts },
  ).write(js);
  return compile(paths, js, join(out, "gate.pack"), schema);
};

/** The gate application's pack opened in the engine, one mutation run and one query reading its
 * row back, no deployment. */
export const smoke = async (paths: Paths): Promise<void> => {
  const packed = await pack(paths, modules(join(paths.root, GATE)));
  const runs = [
    { run: { name: "bench:seed", kind: "mutation", args: { n: 7 }, trace: false } },
    { run: { name: "bench:page", kind: "query", args: { limit: 1 }, trace: false } },
  ];
  const out = execFileSync(paths.bench, ["gate", packed, icu(paths)], {
    encoding: "utf8",
    input: runs.map((run) => `${JSON.stringify(run)}\n`).join(""),
  });
  const settled = out
    .split("\n")
    .filter((line) => line !== "")
    .map((line) => {
      const answer = record(record(JSON.parse(line))?.settled) ?? {};
      return canonical({ outcome: answer.outcome, value: answer.value });
    });
  const expected = [
    { outcome: "returned", value: null },
    { outcome: "returned", value: [{ n: 7, note: null }] },
  ].map((answer) => canonical(answer));
  if (settled.join("\n") !== expected.join("\n")) throw new Error(`the bench gate's runs: ${out}`);
};

/** Each row's answer in Convex's own runtime: a private local backend the gate deploys to. */
export const reference = async (paths: Paths, rows: Row[]): Promise<Map<string, Answer>> => {
  const convex = join(paths.root, "packages/embedded/node_modules/.bin/convex");
  // Inside the package's node_modules, where the Convex CLI finds the convex package it needs;
  // one a process, so gates run side by side never share a project.
  const project = join(
    paths.root,
    `packages/embedded/node_modules/.cache/compat-gate-${process.pid}`,
  );
  mkdirSync(project, { recursive: true });
  writeFileSync(
    join(project, "package.json"),
    JSON.stringify({ private: true, dependencies: { convex: "*" } }),
  );
  writeFileSync(
    join(project, "convex.json"),
    JSON.stringify({ functions: relative(project, paths.app ?? join(paths.root, GATE)) }),
  );
  const backend = await Backend.open("gate", convex, project);
  try {
    execFileSync(convex, ["dev", "--once", "--typecheck", "disable", "--codegen", "disable"], {
      cwd: project,
      env: { ...process.env, ...backend.env },
      stdio: ["ignore", "ignore", "inherit"],
    });
    const answers = new Map<string, Answer>();
    for (const row of rows) {
      const response = await fetch(`${backend.url}/api/${row.kind}`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ path: row.name, args: {}, format: "json" }),
      });
      answers.set(row.name, convexAnswer(await response.json()));
    }
    return answers;
  } finally {
    await backend.close();
    rmSync(project, { recursive: true, force: true });
  }
};

/** A backend's answer: its value, or its error's first line past Convex's request prefix. */
const convexAnswer = (body: unknown): Answer => {
  const fields = record(body) ?? {};
  const logs = Array.isArray(fields.logLines) ? fields.logLines.map(String) : [];
  if (fields.status === "success")
    return { value: JSON.parse(JSON.stringify(fields.value ?? null)), logs };
  const message = decodeText(fields.errorMessage);
  const lines = message.split("\n").filter((line) => !line.startsWith("    at "));
  const first = lines.findIndex((line) => line.includes("Server Error"));
  const text = lines
    .slice(first + 1)
    .join("\n")
    .trim();
  const data = fields.errorData === undefined ? "" : ` ${canonical(fields.errorData)}`;
  return { error: `${text.replace(/^Uncaught /, "").replace(/^Error: /, "")}${data}`, logs };
};

/** Each index's fields by `table.index`, from the functions directory's schema, if it has one. */
const indexes = async (dir: string): Promise<Record<string, string[]>> => {
  const file = join(dir, "schema.ts");
  if (!existsSync(file)) return {};
  const module: Record<string, unknown> = await import(pathToFileURL(file).href);
  const schema = module.default;
  const method: unknown =
    typeof schema === "object" && schema !== null ? Reflect.get(schema, "export") : undefined;
  const exported = typeof method === "function" ? Reflect.apply(method, schema, []) : "{}";
  const out: Record<string, string[]> = {};
  const tables = record(JSON.parse(String(exported)))?.tables;
  for (const table of Array.isArray(tables) ? tables : []) {
    const fields = record(table) ?? {};
    for (const index of Array.isArray(fields.indexes) ? fields.indexes : []) {
      const descriptor = record(index) ?? {};
      out[`${String(fields.tableName)}.${String(descriptor.indexDescriptor)}`] = Array.isArray(
        descriptor.fields,
      )
        ? descriptor.fields.map(String)
        : [];
    }
  }
  return out;
};

/** Each row's answer in QuickJS-ng: the bench binary's `gate` measure over the device pack. */
export const engine = async (
  paths: Paths,
  packed: string,
  rows: Row[],
): Promise<Map<string, Answer>> => {
  const child = spawn(paths.bench, ["gate", packed, icu(paths)], {
    stdio: ["pipe", "pipe", "inherit"],
  });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const send = (line: unknown): void => {
    child.stdin.write(`${JSON.stringify(line)}\n`);
  };
  const answers = new Map<string, Answer>();
  send({ indexes: await indexes(paths.app ?? join(paths.root, GATE)) });
  try {
    for (const row of rows) {
      const wall = WALLS.get(row.name) ?? WALL;
      send({ run: { name: row.name, kind: row.kind, args: {}, wall } });
      for (;;) {
        const next = await lines.next();
        if (next.done === true) throw new Error(`the bench gate ended during ${row.name}`);
        const line = record(JSON.parse(next.value));
        const fetching = line?.fetch;
        if (fetching !== undefined) {
          send({ fetched: await perform(fetching) });
          continue;
        }
        answers.set(row.name, engineAnswer(record(line?.settled) ?? {}));
        break;
      }
    }
  } finally {
    child.stdin.end();
  }
  return answers;
};

/** A fetch a run awaits, performed by Node as Convex's runtime performs it. */
const perform = async (request: unknown): Promise<unknown> => {
  const fields = record(request) ?? {};
  try {
    // As Convex's fetch client (`common/src/http/fetch.rs`, reqwest with `gzip`): redirects are
    // the caller's, the reason phrase is the status's canonical one, and a gzip body arrives
    // decoded without its encoding and length headers.
    const { STATUS_CODES } = await import("node:http");
    const headers = new Headers({ "user-agent": "Convex/1.0", "accept-encoding": "gzip" });
    for (const pair of Array.isArray(fields.headers) ? fields.headers : []) {
      if (Array.isArray(pair)) headers.set(String(pair[0]), String(pair[1]));
    }
    const bytes = record(fields.body)?.$bytes;
    const response = await fetch(String(fields.url), {
      method: typeof fields.method === "string" ? fields.method : "GET",
      headers,
      body: typeof bytes === "string" ? Buffer.from(bytes, "base64") : undefined,
      redirect: "manual",
    });
    const gzip = response.headers.get("content-encoding") === "gzip";
    return {
      answer: {
        status: response.status,
        statusText: STATUS_CODES[response.status] ?? "",
        url: response.url,
        headers: [...response.headers].filter(
          ([name]) => !(gzip && (name === "content-encoding" || name === "content-length")),
        ),
        body: { $bytes: Buffer.from(await response.arrayBuffer()).toString("base64") },
      },
    };
  } catch (error) {
    return { error: String(error) };
  }
};

const engineAnswer = (settled: Record<string, unknown>): Answer => {
  const logs = Array.isArray(settled.logs) ? settled.logs.map(String) : [];
  if (settled.outcome === "returned")
    return { value: JSON.parse(JSON.stringify(settled.value ?? null)), logs };
  if (settled.outcome === "exceeded") return { error: String(settled.message), logs };
  const message = decodeText(settled.message);
  if (message === NEVER) return { error: NEVER, logs };
  const data =
    settled.data === null || settled.data === undefined ? "" : ` ${canonical(settled.data)}`;
  const name = decodeText(settled.name);
  return { error: `${name === "" || name === "Error" ? "" : `${name}: `}${message}${data}`, logs };
};

/**
 * An answer with the binding a minifier named in a thrown "is not a function" message set aside:
 * each runtime's own bundle picks its short names, which no application reads.
 */
const comparable = (answer: string): string =>
  answer.replaceAll(/(?<![\w$.])[A-Za-z_$][\w$]?(\.[\w$]+ is not a function)/g, "_$1");

/** The rows `oracle/reds/` lists (side `compat`), by name: each one's owner and cause. */
const known = (): Map<unknown, string> =>
  new Map(
    Reds.load()
      .filter(({ side }) => side === "compat")
      .map(({ gate, owner, cause }) => [gate, `(owner ${String(owner)}): ${String(cause)}`]),
  );

/**
 * The rows' verdicts, printed; the rows that fail: one either side left unanswered, one that
 * differs unlisted, or one listed that no longer differs, whose row its fix deletes.
 */
export const verdicts = (
  rows: Row[],
  convex: Map<string, Answer>,
  device: Map<string, Answer>,
): Row[] => {
  const differ: Row[] = [];
  const debts = known();
  let reds = 0;
  for (const row of rows) {
    const [hosted, local] = [convex.get(row.name), device.get(row.name)];
    if (hosted === undefined || local === undefined) {
      const silent = hosted === undefined ? "convex" : "the device";
      console.log(`FAIL  ${row.name} was not measured: ${silent} gave no answer`);
      differ.push(row);
      continue;
    }
    const expected = canonical(hosted);
    const answered = canonical(local);
    const passed = comparable(expected) === comparable(answered);
    const listed = debts.get(row.name);
    if (listed !== undefined) {
      console.log(
        passed
          ? `FAIL  ${row.name} is no longer red: delete its row from bench/oracle/reds/`
          : `red   ${row.name} ${listed}`,
      );
      if (passed) differ.push(row);
      else reds += 1;
      continue;
    }
    if (!passed) differ.push(row);
    console.log(`${passed ? "pass" : "FAIL"}  ${row.name}`);
    if (!passed) {
      console.log(`      convex ${expected}`);
      console.log(`      device ${answered}`);
    }
  }
  console.log(
    `${rows.length - differ.length - reds} pass, ${reds} listed red, ${differ.length} fail of ${rows.length} rows`,
  );
  return differ;
};

/**
 * Runs the gate over every row, or over the rows whose name starts with one of `only`'s
 * prefixes; answers the rows that differ.
 */
export const gate = async (paths: Paths, only: string[] = []): Promise<Row[]> => {
  const differ = await rowsGate(paths, only);
  if (
    paths.core === true ||
    paths.app !== undefined ||
    (only.length > 0 && !only.some((prefix) => prefix.startsWith("notes")))
  ) {
    return differ;
  }
  const { notes, scenario } = await import("./notes.ts");
  const { replay } = await import("./replay.ts");
  const replayed = await replay(paths, await notes(paths), scenario);
  for (const [at, verdict] of replayed.entries()) {
    const name = `notes:${String(at).padStart(2, "0")}:${verdict.name}`;
    const passed = verdict.quickjs === verdict.v8 && verdict.diverged === undefined;
    console.log(`${passed ? "pass" : "FAIL"}  ${name}`);
    if (!passed) {
      console.log(`      quickjs ${verdict.quickjs}`);
      console.log(`      v8      ${verdict.v8}`);
      if (verdict.diverged !== undefined) console.log(`      diverged ${verdict.diverged}`);
      differ.push({ name, kind: "query" });
    }
  }
  console.log(`${replayed.length} notes steps replayed in V8`);
  return differ;
};

/** The gate application's rows against Convex's runtime. */
const rowsGate = async (paths: Paths, only: string[]): Promise<Row[]> => {
  const sources = modules(paths.app ?? join(paths.root, GATE));
  const { storeSchema } = await import("./core.ts");
  const packed = await pack(
    paths,
    sources,
    paths.core === true ? (await storeSchema(paths)).encoded : undefined,
  );
  const listed = (await rows(sources, output(paths))).filter(
    (row) =>
      !DEPLOYMENT_ONLY.test(row.name) &&
      (paths.core === true ? !engineOnly(row) : !CORE_ONLY.test(row.name)) &&
      (only.length === 0 || only.some((prefix) => row.name.startsWith(prefix))),
  );
  if (paths.core === true) {
    const { core } = await import("./core.ts");
    const device = await core(paths, packed, listed, canonical);
    const convex = await reference(paths, listed);
    for (const [name, answer] of convex) {
      answer.logs = [];
      if (name === CODED.name) answer.error += ` ${canonical({ code: CODED.code })}`;
    }
    return verdicts(listed, convex, device);
  }
  const device = await engine(paths, packed, listed);
  const asked = only.length === 0 || only.some((prefix) => NUMBERED.name.startsWith(prefix));
  const convex = await reference(paths, asked ? [...listed, NUMBERED] : listed);
  const differ = verdicts(listed, convex, device);
  if (asked) differ.push(...numbered(convex.get(NUMBERED.name)));
  if (only.length === 0 || only.some((prefix) => prefix.startsWith("hoard")))
    differ.push(...(await hoarded(paths, packed)));
  return differ;
};

/** {@link Spelled}: `normalizeId` answers sixteen bytes in the spelling that carried no table
 * number as an id of the table asked, whose number is a stored row's, and `null` for a table the
 * deployment lacks. */
const numbered = (answered: Answer | undefined): Row[] => {
  const { stored, held, lacked } = record(answered?.value) ?? {};
  const number = TableNumber.decode(decodeText(stored));
  const passed =
    number !== undefined && TableNumber.decode(decodeText(held)) === number && lacked === null;
  console.log(`${passed ? "pass" : "FAIL"}  ${NUMBERED.name}`);
  if (passed) return [];
  console.log(`      convex ${canonical(answered ?? {})}`);
  return [NUMBERED];
};

/**
 * A module a call first evaluates (docs/spec/runtime/modules.yaml, Lazy, Failed) is failed by its
 * own run past memory alone. Armed by `armed:arm`, `hoard.ts`'s top level allocates without end,
 * so `hoard:count` and every later call into it (`hoard:again`) end with Convex's memory text.
 * Unarmed in a fresh engine, `armed:blame` runs out of memory, catches it and calls into
 * `hoard.ts`: that run ends past its memory, and a later `hoard:count` answers its value, the
 * module never charged with the caller's memory. Measured, never compared: Convex evaluates
 * every module as it deploys, before any call could arm one.
 */
const hoarded = async (paths: Paths, packed: string): Promise<Row[]> => {
  const count: Row = { name: "hoard:count", kind: "query" };
  const again: Row = { name: "hoard:again", kind: "query" };
  const blame: Row = { name: "armed:blame", kind: "mutation" };
  const armed = await engine(paths, packed, [
    { name: "armed:arm", kind: "mutation" },
    count,
    again,
  ]);
  const blamed = await engine(paths, packed, [blame, count]);
  const cases: [string, Answer | undefined, Answer][] = [
    ["hoard:count (armed)", armed.get(count.name), { error: MEMORY, logs: [] }],
    ["hoard:again (armed)", armed.get(again.name), { error: MEMORY, logs: [] }],
    ["armed:blame", blamed.get(blame.name), { error: MEMORY, logs: [] }],
    ["hoard:count (after blame)", blamed.get(count.name), { value: "0", logs: [] }],
  ];
  const differ: Row[] = [];
  for (const [name, answered, expected] of cases) {
    const passed = canonical(answered ?? {}) === canonical(expected);
    console.log(`${passed ? "pass" : "FAIL"}  ${name}`);
    if (!passed) {
      console.log(`      expected ${canonical(expected)}`);
      console.log(`      device   ${canonical(answered ?? {})}`);
      differ.push({ name, kind: "query" });
    }
  }
  return differ;
};
