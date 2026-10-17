import { existsSync, readFileSync } from "node:fs";
import { arch, cpus, platform, release, totalmem } from "node:os";
import { basename, join } from "node:path";
import { DatabaseSync } from "node:sqlite";

import { type Json, load, record, records, text } from "./json.ts";
import type { Workspace } from "./workspace.ts";

// The packages whose versions decide what a race measures, read from the bench's install.
const PACKAGES = ["@tursodatabase/database-wasm", "playwright", "vite-plus", "vitest", "convex"];

/** What a report was measured on: the source, the toolchain, the machine and the options. */
export const provenance = (workspace: Workspace, config: Record<string, string>): Json => {
  const [commit, change, state] = workspace
    .quiet("jj", [
      "log",
      "--ignore-working-copy",
      "-R",
      workspace.root,
      "-r",
      "@",
      "--no-graph",
      "-T",
      'commit_id ++ " " ++ change_id ++ " " ++ if(empty, "clean", "dirty")',
    ])
    .split(/\s+/);
  const versions: Record<string, string> = { node: process.version };
  for (const name of PACKAGES) {
    const manifest = load(join(workspace.package, "node_modules", name, "package.json"));
    versions[name] = typeof manifest?.version === "string" ? manifest.version : "absent";
  }
  const machine: Record<string, unknown> = {
    platform: `${platform()}-${release()}`,
    machine: arch(),
    cpus: cpus().length,
    memory: String(totalmem()),
  };
  if (process.platform === "darwin") {
    machine.cpu = workspace.quiet("sysctl", ["-n", "machdep.cpu.brand_string"]).trim();
    machine.power = workspace.quiet("pmset", ["-g", "batt"]).split("\n")[0]?.trim() ?? "";
  }
  return {
    source:
      state === undefined ? { commit: "unknown" } : { commit, change, dirty: state === "dirty" },
    versions,
    machine,
    config: { ...config },
  };
};

const hex = (value: unknown): string =>
  value instanceof Uint8Array ? Buffer.from(value).toString("hex") : String(value);
const bytes = (value: unknown): string =>
  value instanceof Uint8Array ? Buffer.from(value).toString("utf8") : String(value);

/**
 * Document revisions a local backend has persisted, by table name: every write of a document
 * appends a revision to the backend's SQLite `documents` log, keyed by the table's own document
 * in `_tables`, so the counts are what the deployment wrote, system tables included.
 */
export const revisions = (database: string): Map<string, number> => {
  const counts = new Map<string, number>();
  if (!existsSync(database)) return counts;
  const connection = new DatabaseSync(database, { readOnly: true });
  try {
    const rows = connection
      .prepare("SELECT table_id, COUNT(*) AS count FROM documents GROUP BY table_id")
      .all();
    const names = new Map<string, string>();
    const statement = connection.prepare(
      "SELECT id, json_value FROM documents WHERE id IN (SELECT DISTINCT table_id FROM documents)",
    );
    for (const row of statement.all()) {
      let name = "?";
      try {
        const decoded: unknown = JSON.parse(bytes(row.json_value));
        if (record(decoded) && typeof decoded.name === "string") name = decoded.name;
      } catch {}
      names.set(hex(row.id), name);
    }
    for (const row of rows) {
      const name = names.get(hex(row.table_id)) ?? "?";
      counts.set(name, (counts.get(name) ?? 0) + Number(row.count));
    }
  } finally {
    connection.close();
  }
  return counts;
};

/** The revisions written since `before`, by table, the busiest first. */
export const since = (
  after: Map<string, number>,
  before: Map<string, number>,
): Record<string, number> =>
  Object.fromEntries(
    [...after]
      .map(([table, count]) => [table, count - (before.get(table) ?? 0)] as const)
      .filter(([, grown]) => grown > 0)
      .sort(([, a], [, b]) => b - a),
  );

/** The order each trial runs the subjects in, drawn from a seed the report records. */
export const schedule = (subjects: readonly string[], trials: number, seed: number): string[][] => {
  let state = seed >>> 0;
  const next = (): number => {
    state = (state + 0x6d2b79f5) >>> 0;
    let mixed = Math.imul(state ^ (state >>> 15), 1 | state);
    mixed = (mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)) ^ mixed;
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 2 ** 32;
  };
  return Array.from({ length: trials }, () => {
    const order = [...subjects];
    for (let index = order.length - 1; index > 0; index -= 1) {
      const other = Math.floor(next() * (index + 1));
      [order[index], order[other]] = [order[other] ?? "", order[index] ?? ""];
    }
    return order;
  });
};

/** Self time per function per thread, from the V8 CPU samples of one Chromium trace. */
export const profile = (path: string, top: number): string => {
  const loaded: unknown = JSON.parse(readFileSync(path, "utf8"));
  const events = record(loaded) ? records(loaded.traceEvents) : records(loaded);
  const names = new Map<string, string>();
  for (const event of events) {
    if (event.ph === "M" && event.name === "thread_name" && record(event.args)) {
      names.set(`${text(event.pid)}:${text(event.tid)}`, text(event.args.name));
    }
  }
  const owners = new Map<string, string>();
  for (const event of events) {
    if (event.name === "Profile") {
      const thread = `${text(event.pid)}:${text(event.tid)}`;
      owners.set(text(event.id), names.get(thread) ?? thread);
    }
  }
  const frames = new Map<string, Map<number, string>>();
  const threads = new Map<string, Map<string, number>>();
  for (const event of events) {
    if (event.name !== "ProfileChunk" || !record(event.args) || !record(event.args.data)) continue;
    const data = event.args.data;
    const cpu = record(data.cpuProfile) ? data.cpuProfile : {};
    const known = frames.get(text(event.id)) ?? new Map<number, string>();
    frames.set(text(event.id), known);
    for (const node of records(cpu.nodes)) {
      const frame = record(node.callFrame) ? node.callFrame : {};
      const name =
        typeof frame.functionName === "string" && frame.functionName !== ""
          ? frame.functionName
          : "(anonymous)";
      known.set(Number(node.id), `${name} ${text(frame.url ?? "")}`);
    }
    const owner = owners.get(text(event.id)) ?? text(event.id);
    const thread = threads.get(owner) ?? new Map<string, number>();
    threads.set(owner, thread);
    const samples = Array.isArray(cpu.samples) ? cpu.samples : [];
    const deltas = Array.isArray(data.timeDeltas) ? data.timeDeltas : [];
    samples.forEach((sample, index) => {
      const name = known.get(Number(sample)) ?? "?";
      thread.set(name, (thread.get(name) ?? 0) + Number(deltas[index] ?? 0));
    });
  }
  const out = [basename(path)];
  const total = (samples: Map<string, number>): number =>
    [...samples.values()].reduce((sum, each) => sum + each, 0);
  for (const [thread, samples] of [...threads].sort(([, a], [, b]) => total(b) - total(a))) {
    const all = total(samples);
    const idle = samples.get("(idle) ") ?? 0;
    out.push(
      `  ${thread}: ${(all / 1000).toFixed(1)} ms sampled, ${((all - idle) / 1000).toFixed(1)} ms busy`,
    );
    for (const [name, micros] of [...samples].sort(([, a], [, b]) => b - a).slice(0, top)) {
      if (name !== "(idle) ")
        out.push(`    ${(micros / 1000).toFixed(1).padStart(8)} ms  ${name.slice(0, 140)}`);
    }
  }
  return out.join("\n");
};
