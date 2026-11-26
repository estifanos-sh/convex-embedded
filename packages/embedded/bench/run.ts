/**
 * The bench's one command (`node packages/embedded/bench/run.ts --help`): the Linear store race in
 * browsers or on the Node addon, the replication workloads and product checks against a private
 * local backend, and the merge trace race with the fold and chunk parity. SPEC.md specifies
 * the Linear race; each report lands under `target/bench`.
 */
import { spawn, spawnSync } from "node:child_process";
import { randomBytes, randomInt } from "node:crypto";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { basename, dirname, join, relative, resolve } from "node:path";
import { createInterface } from "node:readline";
import { parseArgs } from "node:util";

import { Backend } from "../../../tools/backend.ts";
import { Cloud } from "./runner/cloud.ts";
import { LogTail } from "./logtail.ts";
import { Functions, Verdicts, type Window } from "./runner/functions.ts";
import { type Json, load, record, records } from "./runner/json.ts";
import { Linear } from "./runner/linear.ts";
import { Folds, TRACES, mergeTable, traces } from "./runner/merge.ts";
import { Monitor, type Verdict } from "./runner/monitor.ts";
import { NearbyCheck } from "./runner/nearby.ts";
import { gaps, profile, provenance, revisions, schedule, type Span } from "./runner/machine.ts";
import { Scale } from "./runner/scale.ts";
import { Tap } from "./runner/tap.ts";
import { Workspace } from "./runner/workspace.ts";
import { Table } from "./ab/table.ts";

const HELP = `node packages/embedded/bench/run.ts [options]   (lists are comma-separated)

  --race linear|merge|scale|memory|ab|fields|nearby|slot|lease
                            stores on Linear data (default), the merge engine on editing traces,
                            every scale gate (the quadratics audit's and the G-series cost
                            laws), one table, failing on any red, a device's resident and peak
                            memory (crates/bench, printed), or the A/B harness: each
                            case's two sides interleaved operation by operation in one process
                            (bench/ab; iOS and Android: native/diagnose.ts --ab)
                            or the field log's gates against a private backend, or with
                            --cloud URL that preview, no device (fields: walker/fieldlog.ts,
                            each function's reads from its log; FIELDLOG_ONLY picks sections),
                            or two Node devices finding each other by DNS-SD and linking by
                            key, locally and through a local relay; a Chromium and a WebKit
                            device, relayed, to Node and to each other, and the browser
                            module's allocations a relayed frame (bench/runner/nearby.ts),
                            or the device key's secret slot on --host node, bun or browser
                            (bench/slot: an open, a clear, a reopen, a second principal
                            and two deployments), or the store's owner lease on --host node:
                            a second process's open waits for the first's close (bench/lease)
  --host browser|node|bun   browsers (default), or Node or Bun processes on the addon
  --venue device|backend|cloud
                            with --host node, bun or browser: the store alone (default), or
                            replicating with a private local backend (scales are notes, default
                            200); in the browsers the product checks run on browser devices;
                            cloud: the backend venue's workloads on Convex cloud previews, but
                            those that dial a local hop or restart the backend
  --cloud URL[,URL]         with --venue cloud and --host node: the preview our application runs
                            on, then the one plain Convex's controls run on (for a workload that
                            runs them), each deployed first; with --host browser our preview alone
  --scales N,...            issue counts (default 10000,100000)
  --operations N            reads and writes per workload (default 200)
  --batch N                 rows per load transaction (default 500)
  --subjects S,...          embedded, lsm-engine, hand-oracle (default), and
                            the diagnostics embedded-dev and embedded-heap
  --trials N                browser trials, each subject once in an order of its own (default 3)
  --seed N                  the seed the trials' orders are drawn from (default random)
  --browsers B,...          chromium, webkit, firefox (default chromium,webkit)
  --workloads W,...         after load: hydrate, list, filter, point, detail, write, text, items,
                            page, files; with --venue backend the replication workloads and
                            product checks (converge, kinds, drain-text, ..., typists-N[-fields-F]),
                            in the browsers converge, offline, failover, carried, reload, unlanded, logs,
                            restart, settled, handshake, session, editor, drafts, shared
  --traces T,...            the merge race's traces (default the four sequential ones)
  --trace DIR               one Chromium trace per workload, with its hottest functions shown
  --cases C,...             the A/B cases to run, by name prefix (default every case)
  --rounds N                A/B rounds, each timing both sides (default 300)
  --against REV             with --race ab --host node|bun: each case's own operation on REV's
                            build (a) and this checkout's (b), both in one process
  --heap                    with --race ab --host node: both builds' addons count their
                            allocations (crates/heap), each case's sides read per operation
  --out PREFIX              report prefix (default target/bench/linear or target/bench/merge)`;

// The workloads after load, in the order `Race.WORKLOADS` (bench/linear/measure.ts) runs them.
const WORKLOADS = [
  "hydrate",
  "list",
  "filter",
  "point",
  "detail",
  "write",
  "text",
  "items",
  "page",
  "files",
];
// The embedded-only field and file workloads, which a browser race runs once.
const FEATURES = new Set(["text", "items", "page", "files"]);
// The product checks (bench/checks.ts), and beside them any `typists-N` or `typists-N-fields-F`.
const CHECKS = [
  "converge",
  "converge-edit",
  "nest",
  "found",
  "found-1",
  "converge-1",
  "head",
  "refuse",
  "split",
  "install",
  "fields",
  "drain",
  "drain-text",
  "late",
  "hosted",
  "hosted-read",
  "kinds",
  "drain-kinds",
  "revisions",
  "search",
  "search-hosted",
  "batched",
  "ties",
  "files",
  "forged",
  "basezero",
  "taken",
  "copied",
  "letgo",
  "pushes",
  "inserts",
  "behind",
  "behind-limit",
  "seeds",
  "actions",
  "parts",
  "nested",
  "joined",
  "ceiling",
  "parity",
  "unread",
  "removed",
  "disclosed",
  "disclose",
  "tailed",
  "unlanded",
  "logs",
  "signin",
  "principal",
  "shared",
  "shared-plain",
  "carry",
  "carry-plain",
  "keyrings",
  "sealed",
  "directory",
  "refs",
  "owners",
  "spread",
  "blocks",
  "callsize",
  "minted",
  "epochs",
  "diverged",
  "foreign",
  "terminal",
  "settled",
  "handshake",
  "reads",
  "opening",
  "stored",
  "idle",
  "ended",
  "reclaim",
  "untyped",
  "thrown",
  "posted",
  "held",
  "watch",
  "refused",
  "withheld",
  "pulled",
  "mismatch",
  "reset",
  "restore",
  "demand",
  "overlap-open",
  "overlap-change",
  "reopen",
  "paged",
  "persisted",
  "resumed",
  "priority",
  "open",
  "listed",
  "lazy",
  "edited",
  "touched",
  "gap",
  "cold",
  "relaunch",
  "written",
  "gone",
  "reconnect",
  "resume",
  "midrun",
  "raw",
  "reread",
  "refile",
  "lineage",
  "swapped",
  "stale",
  "large",
  "hosted-list",
  "unions",
  "plain",
  "structured",
  "landed",
  "typists-2",
  "typists-10",
  "typists-10-fields-5",
];
const TYPISTS = /^typists-[1-9]\d*(-fields-[1-9]\d*)?(-edit)?$|^drain(-text)?-[1-9]\d*(-edit)?$/;
// Convex's sync worker reruns an invalidated subscription and sends nothing when the rerun answers
// what the last run did (`crates/sync/src/state.rs`, `complete_fetch`); this counts those reruns.
// A restart of the backend zeroes it, so a workload that restarts it has no count.
const DEDUPLICATED = "sync_query_result_dedup_total";
// The product checks on browser devices, in the order they run: `restart` last, so a function log
// stream its restart breaks loses no other check's functions.
const BROWSER_CHECKS = [
  "converge",
  "offline",
  "failover",
  "carried",
  "reload",
  "unlanded",
  "logs",
  "restart",
  "settled",
  "handshake",
  "session",
  "drafts",
  "editor",
  "shared",
];
// The workloads of the backend venue, in the order it runs them (bench/replication.ts).
const REPLICATION = [
  "remote-edits",
  "remote-edits-hidden",
  "catch-up",
  "push",
  "push-refused",
  "keystrokes",
  "text-catch-up",
  ...CHECKS,
];
const NAMED = ["shapes"];
// The workloads a cloud preview cannot run, each with why: most dial their deployment through
// `Hop`, a TCP relay on loopback, which `settled` and `reread` have run through to a preview over
// TLS; the rest are not run that way yet.
const HOP = "it dials through a loopback TCP hop, not yet run over TLS to a preview";
const LOCAL_HOP: Record<string, string> = {
  handshake: HOP,
  open: HOP,
  paged: HOP,
  unlanded: HOP,
  written: HOP,
  resumed: "it restarts the backend",
};
const SUBJECTS = ["embedded", "lsm-engine", "hand-oracle"];
const ALL_SUBJECTS = new Set([...SUBJECTS, "embedded-dev", "embedded-heap"]);
const SEQUENTIAL = ["automerge-paper", "seph-blog1", "rustcode", "sveltecomponent"];
const TRACE_TOP = 25;

const workspace = new Workspace();
const ours = new Map<number, string>();

const { values } = parseArgs({
  options: {
    race: { type: "string", default: "linear" },
    host: { type: "string", default: "browser" },
    venue: { type: "string", default: "device" },
    cloud: { type: "string" },
    scales: { type: "string" },
    operations: { type: "string" },
    batch: { type: "string" },
    subjects: { type: "string" },
    trials: { type: "string", default: "3" },
    seed: { type: "string" },
    browsers: { type: "string" },
    workloads: { type: "string" },
    traces: { type: "string" },
    trace: { type: "string" },
    out: { type: "string" },
    cases: { type: "string" },
    rounds: { type: "string" },
    against: { type: "string" },
    heap: { type: "boolean" },
    help: { type: "boolean", short: "h" },
  },
});

const list = (value: string | undefined): string[] | undefined =>
  value === undefined ? undefined : value.split(",").filter(Boolean);
const numbers = (value: string | undefined): number[] | undefined =>
  list(value)?.map((each) => {
    const parsed = Number(each);
    if (!Number.isInteger(parsed) || parsed < 1) throw new Error(`not a positive count: ${each}`);
    return parsed;
  });
/** The environment the race reads its options from: the ones given. */
const flags = (given: Record<string, string | undefined>): Record<string, string> =>
  Object.fromEntries(
    Object.entries(given).filter((entry): entry is [string, string] => entry[1] !== undefined),
  );
const at = (prefix: string, suffix: string): string =>
  join(dirname(prefix), `${basename(prefix)}.${suffix}`);
const port = (): Promise<number> =>
  new Promise((done, fail) => {
    const server = createServer();
    server.once("error", fail);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      server.close(() =>
        typeof address === "object" && address !== null ? done(address.port) : fail(address),
      );
    });
  });

/** The addon directory name, as Node spells `process.platform-process.arch`. */
const addonTarget = (): string => {
  if (process.platform !== "linux") return `${process.platform}-${process.arch}`;
  const report: unknown = process.report.getReport();
  const glibc =
    record(report) && record(report.header) && report.header.glibcVersionRuntime !== undefined;
  return `linux-${process.arch}-${glibc ? "gnu" : "musl"}`;
};

/** Warn when heavy work ran beside the race, as it began (`before`) or as it ended. */
const quiet = (before: readonly string[]): void => {
  const others = [...new Set([...before, ...Monitor.others(ours)])];
  if (others.length > 0) {
    console.warn(
      "not quiet: other heavy work ran beside the race, so its timings are skewed: " +
        others.join("; "),
    );
  }
};

/** Show the report the race in `name` wrote; return each failed check and run. */
const show = (prefix: string, name: string): string[] => {
  const report = Linear.open(at(prefix, `${name}.json`));
  if (report === undefined) throw new Error(`the ${name} race wrote no report`);
  return report.show();
};

const fail = (what: string, failures: readonly string[]): void => {
  if (failures.length > 0) throw new Error(`${what}:\n${failures.join("\n")}`);
};

/** The pack compiler and ICU data the race's application build and every device it opens need. */
const deviceArtifacts = async (): Promise<void> => {
  await workspace.build("packer");
  await workspace.build("icu");
};

/** Build what a Node race loads: the package, the addon, and the race's own Node build. */
const nodeBuild = async (heap: boolean): Promise<string> => {
  await workspace.must(workspace.vp, ["pack"], { cwd: workspace.package });
  await workspace.build("native", ...(heap ? ["--heap"] : []));
  await deviceArtifacts();
  await workspace.must(workspace.vp, ["build", "--config", "bench/node.config.ts"], {
    cwd: workspace.package,
  });
  return heap
    ? join(workspace.target, "heap/native/convex-embedded.node")
    : join(workspace.package, "dist/native", addonTarget(), "convex-embedded.node");
};
const nodeRunners = (): string => join(workspace.package, "node_modules/.cache/linear-node-build");

/**
 * Build what the product checks on browser devices load: the package with its browser module,
 * the checks' Node build, which drives each device's browser, and the page each device serves
 * (`bench/tabs.config.ts`), whose directory it answers.
 */
const pageBuild = async (): Promise<string> => {
  await workspace.must(workspace.vp, ["pack"], { cwd: workspace.package });
  await workspace.build("wasm");
  await deviceArtifacts();
  await workspace.must(workspace.vp, ["build", "--config", "bench/node.config.ts"], {
    cwd: workspace.package,
  });
  await workspace.must(workspace.vp, ["build", "--config", "bench/tabs.config.ts"], {
    cwd: workspace.package,
  });
  return join(workspace.package, "node_modules/.cache/tabs-build");
};

/**
 * The embedded store in Node or Bun (`runtime`) processes on the addon: each scale loads in a
 * process of its own, then each workload runs in its own over the store the load left, so every
 * row's `maxRss` is its phase's alone.
 */
const nodeRace = async (
  runtime: string,
  prefix: string,
  scales: number[],
  heap: boolean,
): Promise<void> => {
  const addon = await nodeBuild(heap);
  // The store is this race's alone: another race of the checkout beside it never removes it.
  const stores = mkdtempSync(join(tmpdir(), "bench-linear-node-"));
  const env = workspace.environment({
    ...flags({
      EMBEDDED_LINEAR_OPERATIONS: values.operations,
      EMBEDDED_LINEAR_BATCH: values.batch,
      EMBEDDED_LINEAR_OUT: prefix,
      EMBEDDED_LINEAR_HEAP: heap ? "1" : undefined,
    }),
    CONVEX_EMBEDDED_NATIVE: addon,
    EMBEDDED_LINEAR_STORES: stores,
    EMBEDDED_LINEAR_RUN: randomBytes(4).toString("hex"),
  });
  const wanted = list(values.workloads);
  const before = Monitor.others(ours);
  const written: string[] = [];
  try {
    for (const scale of scales) {
      // Reads before writes, as `Race.WORKLOADS` orders them, so each process's oracle knows
      // every write the store holds.
      for (const phase of ["load", ...WORKLOADS.filter((name) => wanted?.includes(name) ?? true)]) {
        await workspace.must(runtime, [join(nodeRunners(), "node.mjs")], {
          cwd: workspace.package,
          env: { ...env, EMBEDDED_LINEAR_SCALES: String(scale), EMBEDDED_LINEAR_PHASE: phase },
        });
        written.push(at(prefix, `${runtime}.${scale}.${phase}.json`));
      }
    }
  } finally {
    rmSync(stores, { recursive: true, force: true });
  }
  const reports = written.map((path) => load(path)).filter((each) => each !== undefined);
  writeFileSync(
    at(prefix, `${runtime}.json`),
    JSON.stringify(
      {
        browser: runtime,
        certificates: Object.assign(
          {},
          ...reports.map((each) => (record(each.certificates) ? each.certificates : {})),
        ),
        rows: reports.flatMap((each) => records(each.rows)),
        checks: reports.flatMap((each) => records(each.checks)),
      },
      null,
      2,
    ),
  );
  const failed = show(prefix, runtime);
  quiet(before);
  fail(`the ${runtime} race`, failed);
};

/**
 * The A/B harness: every case's pair in one Node or Bun process on the addon, or in each browser's
 * store worker on the WASM module; each host's rows are written to `PREFIX.HOST.json`.
 */
const abRace = async (prefix: string): Promise<void> => {
  const given = flags({ EMBEDDED_AB_CASES: values.cases, EMBEDDED_AB_ROUNDS: values.rounds });
  if (values.host === "browser") {
    await workspace.must(workspace.vp, ["pack"], { cwd: workspace.package });
    await workspace.build("wasm");
    await deviceArtifacts();
    for (const browser of list(values.browsers) ?? ["chromium", "webkit"]) {
      const report = at(prefix, `${browser}.json`);
      const code = await vitest(
        `ab-${browser}`,
        workspace.environment({ ...given, EMBEDDED_AB_OUT: report }),
      );
      if (code !== 0) throw new Error(`the A/B harness failed in ${browser}`);
      for (const row of records(load(report)?.rows)) console.log(Table.line(row as never));
    }
    return;
  }
  const runtime = values.host;
  if (runtime !== "node" && runtime !== "bun")
    throw new Error(`--race ab runs with --host browser, node or bun, not ${runtime}`);
  const heap = values.heap === true;
  const against = values.against === undefined ? undefined : await abBuilt(values.against, heap);
  const addon = await nodeBuild(heap);
  const stores = mkdtempSync(join(tmpdir(), "bench-ab-"));
  try {
    // A side's JavaScript allocations are read off the heap between collections (`ab/node.ts`).
    const exposed = runtime === "node" ? ["--expose-gc", "--max-semi-space-size=128"] : [];
    await workspace.must(runtime, [...exposed, join(nodeRunners(), "ab.mjs")], {
      cwd: workspace.package,
      env: workspace.environment({
        ...given,
        ...(against === undefined ? {} : { EMBEDDED_AB_AGAINST: against }),
        ...(heap ? { EMBEDDED_LINEAR_HEAP: "1" } : {}),
        CONVEX_EMBEDDED_NATIVE: addon,
        EMBEDDED_AB_STORES: stores,
        EMBEDDED_AB_OUT: at(prefix, `${runtime}.json`),
      }),
    });
  } finally {
    rmSync(stores, { recursive: true, force: true });
  }
};

/**
 * The S1 slot gate (docs/spec/sync/keys.yaml, Slot): in a Node or Bun process on the addon, or in
 * each browser's store worker on the WASM module; each host's report is `PREFIX.HOST.json`.
 */
const slotRace = async (prefix: string): Promise<void> => {
  if (values.host === "browser") {
    await workspace.must(workspace.vp, ["pack"], { cwd: workspace.package });
    await workspace.build("wasm");
    await deviceArtifacts();
    for (const browser of list(values.browsers) ?? ["chromium", "webkit"]) {
      const code = await vitest(
        `slot-${browser}`,
        workspace.environment({ EMBEDDED_SLOT_OUT: at(prefix, `${browser}.json`) }),
      );
      if (code !== 0) throw new Error(`the slot gate failed in ${browser}`);
    }
    return;
  }
  const runtime = values.host;
  if (runtime !== "node" && runtime !== "bun")
    throw new Error(`--race slot runs with --host browser, node or bun, not ${runtime}`);
  const addon = await nodeBuild(false);
  await workspace.must(runtime, [join(nodeRunners(), "slot.mjs")], {
    cwd: workspace.package,
    env: workspace.environment({
      CONVEX_EMBEDDED_NATIVE: addon,
      EMBEDDED_SLOT_OUT: at(prefix, `${runtime}.json`),
    }),
  });
};

/**
 * The A/B harness module and addon of revision `rev`, built in a checkout of their own under the
 * machine's temporary directory, kept by commit so a later race against it builds nothing:
 * `MODULE|ADDON`, which `ab.mjs` loads beside its own build. With `heap`, the addon counts its heap.
 */
const abBuilt = async (rev: string, heap: boolean): Promise<string> => {
  const commit = workspace
    .read("jj", ["log", "-r", rev, "--no-graph", "-T", "commit_id"], { cwd: workspace.root })
    .trim();
  const root = join(tmpdir(), "convex-embedded-ab", commit);
  const built = join(root, "packages/embedded");
  const module = join(built, "node_modules/.cache/linear-node-build/ab.mjs");
  const data = join(built, "dist/icu/icu.dat");
  const beside = join(dirname(module), "assets/icu/icu.dat");
  const addon = heap
    ? join(root, "target/heap/native/convex-embedded.node")
    : join(built, "dist/native", addonTarget(), "convex-embedded.node");
  if (![module, addon, data, beside].every((file) => existsSync(file))) {
    const name = `ab-${commit.slice(0, 12)}`;
    rmSync(root, { recursive: true, force: true });
    mkdirSync(dirname(root), { recursive: true });
    await workspace.must("jj", ["workspace", "add", root, "-r", commit, "--name", name]);
    try {
      await workspace.must("pnpm", ["install", "--offline"], { cwd: root });
      await workspace.must(workspace.vp, ["pack"], { cwd: built });
      await workspace.must(
        "node",
        [join(root, "tools/build.ts"), "native", ...(heap ? ["--heap"] : [])],
        { cwd: root },
      );
      for (const artifact of ["packer", "icu"])
        await workspace.must("node", [join(root, "tools/build.ts"), artifact], { cwd: root });
      await workspace.must(workspace.vp, ["build", "--config", "bench/node.config.ts"], {
        cwd: built,
      });
      // A revision whose `packaged` looks beside the module that asks finds the data nowhere in
      // a bundle's output unless it stands there.
      for (const next of [dirname(module), dirname(dirname(beside))]) {
        mkdirSync(join(next, "icu"), { recursive: true });
        copyFileSync(data, join(next, "icu/icu.dat"));
      }
    } finally {
      await workspace.must("jj", ["workspace", "forget", name]);
    }
  }
  return `${module}|${addon}`;
};

/** One browser's runs, gathered into its report; a noisy run's rows are kept and marked invalid. */
class Runs {
  readonly browser: string;
  readonly entries: Json[] = [];

  constructor(browser: string) {
    this.browser = browser;
  }

  add(
    path: string,
    run: { trial: number; subject: string; mode: string },
    verdict: Verdict,
    code: number,
  ): void {
    const written = load(path) ?? {};
    const valid = verdict.quiet && code === 0;
    this.entries.push({
      ...run,
      code,
      machine: verdict.encode(),
      page: written.page ?? null,
      certificates: record(written.certificates) ? written.certificates : {},
      rows: records(written.rows).map((row) => ({ ...row, trial: run.trial, valid })),
      checks: records(written.checks).map((check) => ({ ...check, trial: run.trial })),
    });
  }

  write(path: string, header: Json): void {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(
      path,
      JSON.stringify(
        {
          ...header,
          browser: this.browser,
          certificates: Object.assign(
            {},
            ...this.entries.map((entry) => (record(entry.certificates) ? entry.certificates : {})),
          ),
          runs: this.entries.map(({ rows: _rows, checks: _checks, ...rest }) => rest),
          rows: this.entries.flatMap((entry) => records(entry.rows)),
          checks: this.entries.flatMap((entry) => records(entry.checks)),
        },
        null,
        2,
      ),
    );
  }
}

const vitest = (project: string, env: NodeJS.ProcessEnv): Promise<number> =>
  workspace.run(
    workspace.vp,
    [
      "test",
      "run",
      "--config",
      "bench/vite.config.ts",
      "--project",
      project,
      "--disableConsoleIntercept",
    ],
    { cwd: workspace.package, env },
  );

/** One subject at one scale: a cold run in a fresh profile, then its restart on the same port. */
const pair = async (
  runs: Runs,
  given: Record<string, string>,
  run: { trial: number; subject: string; scale: number },
): Promise<void> => {
  const identity = randomBytes(4).toString("hex");
  const served = String(await port());
  const reports = join(workspace.scratch, "runs");
  mkdirSync(reports, { recursive: true });
  const profileDir = mkdtempSync(join(tmpdir(), `bench-${runs.browser}-`));
  try {
    for (const mode of ["run", "restart"]) {
      const out = join(reports, `${runs.browser}.${run.trial}.${run.subject}.${run.scale}.${mode}`);
      rmSync(`${out}.json`, { force: true });
      const monitor = new Monitor(ours).start();
      const code = await vitest(
        `linear-${runs.browser}`,
        workspace.environment({
          ...given,
          EMBEDDED_LINEAR_SUBJECTS: run.subject,
          EMBEDDED_LINEAR_SCALES: String(run.scale),
          EMBEDDED_LINEAR_MODE: mode,
          EMBEDDED_LINEAR_ID: identity,
          EMBEDDED_LINEAR_PROFILE: profileDir,
          EMBEDDED_LINEAR_PORT: served,
          EMBEDDED_LINEAR_OUT: out,
        }),
      );
      runs.add(
        `${out}.json`,
        { trial: run.trial, subject: run.subject, mode },
        monitor.stop(),
        code,
      );
      if (code !== 0) return;
    }
  } finally {
    rmSync(profileDir, { recursive: true, force: true });
  }
};

/**
 * The subjects in each browser, every run in a browser process and fresh profile of its own: one
 * process opens it cold, loads it and runs the workloads, a second reopens the store it left. A
 * monitor samples the machine through each run, and a run that was not quiet is marked invalid.
 */
const browserRace = async (prefix: string): Promise<void> => {
  const subjects = list(values.subjects) ?? SUBJECTS;
  const unknown = subjects.filter((subject) => !ALL_SUBJECTS.has(subject));
  if (unknown.length > 0) throw new Error(`unknown subjects ${unknown.join(", ")}`);
  const browsers = list(values.browsers) ?? ["chromium", "webkit"];
  const scales = numbers(values.scales) ?? [10_000, 100_000];
  const trials = numbers(values.trials)?.[0] ?? 3;
  const seed = values.seed === undefined ? randomInt(2 ** 31) : Number(values.seed);
  const orders = schedule(subjects, trials, seed);
  const trace = values.trace === undefined ? undefined : resolve(values.trace);
  const given = flags({
    EMBEDDED_LINEAR_OPERATIONS: values.operations,
    EMBEDDED_LINEAR_BATCH: values.batch,
    EMBEDDED_LINEAR_TRACE: trace,
    EMBEDDED_LINEAR_WORKLOADS: values.workloads,
  });
  await workspace.must(workspace.vp, ["pack"], { cwd: workspace.package });
  if (trace === undefined) {
    await workspace.build("wasm");
  } else {
    // A traced run profiles the module with function names, which lands outside `dist`.
    await workspace.build("wasm", "--names");
    const served = join(workspace.package, "dist/wasm");
    mkdirSync(served, { recursive: true });
    for (const name of ["index.wasm", "icu.wasm"]) {
      copyFileSync(join(workspace.target, "names/wasm", name), join(served, name));
    }
  }
  await workspace.build("bench");
  await deviceArtifacts();
  if (subjects.includes("embedded-heap")) {
    await workspace.build("wasm", "--heap");
    given.EMBEDDED_LINEAR_HEAP = join(workspace.target, "heap/wasm");
  }
  const header = { seed, orders, provenance: provenance(workspace, given) };
  const named = given.EMBEDDED_LINEAR_WORKLOADS?.split(",") ?? WORKLOADS;
  const ranked = named.filter((name) => !FEATURES.has(name)).join(",") || "none";
  for (const browser of browsers) {
    const runs = new Runs(browser);
    for (const [trial, order] of orders.entries()) {
      for (const subject of order) {
        for (const scale of scales) {
          // The field and file workloads read none of the Linear data: they run once, in the
          // first trial at the first scale.
          const once = trial === 0 && scale === scales[0];
          await pair(
            runs,
            { ...given, ...(once ? {} : { EMBEDDED_LINEAR_WORKLOADS: ranked }) },
            { trial, subject, scale },
          );
          given.EMBEDDED_LINEAR_PREBUILT = "1";
        }
      }
    }
    runs.write(at(prefix, `${browser}.json`), header);
  }
  const failed = browsers.flatMap((browser) => show(prefix, browser));
  if (trace !== undefined && existsSync(trace)) {
    for (const file of readdirSync(trace)
      .filter((name) => name.endsWith(".json"))
      .sort()) {
      console.log(profile(join(trace, file), TRACE_TOP));
    }
  }
  fail("the Linear bench", failed);
};

/**
 * Deploy an application's functions (the bench's by default) to `backend` from a throwaway
 * project in the build cache.
 */
const fieldsRace = async (prefix: string, cloud: Cloud | undefined): Promise<void> => {
  await workspace.must(workspace.vp, ["build", "--config", "bench/walker.config.ts"], {
    cwd: workspace.package,
  });
  const walker = join(workspace.package, "node_modules/.cache/walker-build/walker.mjs");
  await using local =
    cloud === undefined
      ? await Backend.open(`fields-${process.pid}`, workspace.bin("convex"), workspace.package)
      : undefined;
  const backend = cloud ?? local;
  if (backend === undefined) return;
  const project = await deploy(backend);
  const log = `${prefix}-functions.jsonl`;
  const logs = LogTail.open(
    workspace.bin("convex"),
    ["logs", "--jsonl", "--success", "--history"],
    { cwd: project, env: workspace.environment(backend.env) },
    log,
  );
  try {
    await workspace.must("node", ["--no-warnings", walker, "fence"]);
    await workspace.must("node", ["--no-warnings", walker, "fieldlog", backend.url, log], {
      tails: [logs],
      env: workspace.environment({
        ...backend.env,
        FIELDLOG_CONVEX: workspace.bin("convex"),
        FIELDLOG_PROJECT: project,
      }),
    });
  } finally {
    await logs.close();
    rmSync(project, { recursive: true, force: true });
  }
};

const deploy = async (
  backend: Backend | Cloud,
  functions = join(workspace.package, "bench/linear/convex"),
): Promise<string> => {
  const cache = join(workspace.package, "node_modules/.cache");
  mkdirSync(cache, { recursive: true });
  const project = mkdtempSync(join(cache, "linear-backend-app-"));
  writeFileSync(
    join(project, "package.json"),
    JSON.stringify({ private: true, dependencies: { convex: "*" } }),
  );
  writeFileSync(
    join(project, "convex.json"),
    JSON.stringify({
      functions: relative(project, functions),
    }),
  );
  const args = ["dev", "--once", "--typecheck", "disable", "--codegen", "disable"];
  try {
    if (backend instanceof Backend) {
      await workspace.must(workspace.bin("convex"), args, {
        cwd: project,
        env: workspace.environment(backend.env),
      });
    } else {
      const ran = spawnSync(workspace.bin("convex"), args, {
        cwd: project,
        env: workspace.environment(backend.env),
        encoding: "utf8",
        stdio: ["ignore", "pipe", "pipe"],
        timeout: 600_000,
      });
      const transcript = `${ran.stdout}${ran.stderr}`;
      if (ran.status !== 0 || !backend.deployed(transcript))
        throw new Error(`the deploy to ${backend.url} did not land there:\n${transcript}`);
    }
  } catch (error) {
    rmSync(project, { recursive: true, force: true });
    throw error;
  }
  return project;
};

/**
 * What the `session`, `editor` and `drafts` checks drive: the notes demo's functions on a private backend of
 * their own, since the race's backend holds the bench's application, and the demo's production
 * build made against a hop's port, which the check listens on.
 */
/**
 * The relay the browser `shared` check's devices link through: a stock relay
 * (`bench endpoint relay`) behind a counting hop ({@link Tap}), whose URL the deployment's
 * `CONVEX_EMBEDDED_RELAYS` names, which its directory hands each device.
 */
const relayVenue = async (): Promise<{ tap: Tap; close: () => void }> => {
  await workspace.cargo("-p", "bench", "--release", "--features", "endpoint");
  const relay = spawn(join(workspace.target, "release/bench"), ["endpoint", "relay"], {
    stdio: ["pipe", "pipe", "inherit"],
  });
  const ended = () => relay.stdin?.end("\n");
  try {
    const line = await new Promise<string>((resolve, reject) => {
      relay.once("exit", (code) => reject(new Error(`the relay exited ${String(code)}`)));
      createInterface({ input: relay.stdout ?? process.stdin }).once("line", resolve);
    });
    const [ready, url] = line.split(" ");
    if (ready !== "ready" || url === undefined) throw new Error(`the relay said ${line}`);
    const tap = await Tap.open(url);
    return {
      tap,
      close: () => {
        tap.close();
        ended();
      },
    };
  } catch (error) {
    ended();
    throw error;
  }
};

const demoVenue = async (): Promise<{
  env: Record<string, string>;
  close: () => Promise<void>;
}> => {
  // The build writes the pack digest the deployment names into the demo's generated module, so
  // it runs before the deploy.
  const hop = await port();
  const built = join(workspace.package, "node_modules/.cache/session-build");
  await workspace.must(workspace.vp, ["build", "--outDir", built, "--emptyOutDir"], {
    cwd: join(workspace.root, "demos/notes/web"),
    env: workspace.environment({ VITE_CONVEX_URL: `http://127.0.0.1:${hop}` }),
  });
  const backend = await Backend.open(
    `demo-${process.pid}`,
    workspace.bin("convex"),
    workspace.package,
  );
  let project: string | undefined;
  try {
    project = await deploy(backend, join(workspace.root, "demos/notes/convex"));
    const made = project;
    return {
      env: {
        EMBEDDED_CHECKS_DEMO: built,
        EMBEDDED_CHECKS_DEMO_URL: backend.url,
        EMBEDDED_CHECKS_DEMO_PORT: String(hop),
      },
      close: async () => {
        rmSync(made, { recursive: true, force: true });
        await backend.close();
      },
    };
  } catch (error) {
    if (project !== undefined) rmSync(project, { recursive: true, force: true });
    await backend.close();
    throw error;
  }
};

const EMPTY_ZIP = Buffer.concat([Buffer.from([0x50, 0x4b, 0x05, 0x06]), Buffer.alloc(18)]);

/**
 * What the `foreign` check meets on a local backend: a second private backend of the bench's
 * application, whose state is its own, as another deployment a device's store was not synced with;
 * on a cloud venue the plain preview is that deployment.
 */
const foreignVenue = async (): Promise<{
  env: Record<string, string>;
  close: () => Promise<void>;
}> => {
  const backend = await Backend.open(
    `foreign-${process.pid}`,
    workspace.bin("convex"),
    workspace.package,
  );
  let project: string | undefined;
  try {
    project = await deploy(backend);
    const made = project;
    return {
      env: { EMBEDDED_BENCH_FOREIGN_URL: backend.url },
      close: async () => {
        rmSync(made, { recursive: true, force: true });
        await backend.close();
      },
    };
  } catch (error) {
    if (project !== undefined) rmSync(project, { recursive: true, force: true });
    await backend.close();
    throw error;
  }
};

/** A workload's timed part in epoch seconds, else its whole process (`ran`). */
/** The wall clock in nanoseconds since the epoch, as the backend stamps a commit. */
const nanoseconds = (): bigint => BigInt(Date.now()) * 1_000_000n;

const timed = (path: string, ran: [number, number]): [number, number] => {
  const report = load(path);
  const span = report?.timed;
  return Array.isArray(span) && span.length === 2 ? [Number(span[0]), Number(span[1])] : ran;
};

/** The spans a report names in `windows`, each a part of its workload's own. */
const phased = (path: string, name: string): Window[] => {
  const spans = load(path)?.windows;
  if (!record(spans)) return [];
  return Object.entries(spans).flatMap(([phase, span]) =>
    Array.isArray(span) && span.length === 2
      ? [{ name: `${name} ${phase}`, first: Number(span[0]), last: Number(span[1]) }]
      : [],
  );
};

/**
 * The replication workloads and product checks against a private local backend the bench's
 * application is deployed to, each in a Node or Bun (`runtime`) process of its own; then what the
 * backend ran over each timed part, and the checks' verdicts. A red check is a counted result: the
 * rest still run.
 */
const backendRace = async (
  runtime: string,
  prefix: string,
  scales: number[],
  heap: boolean,
  browsers: readonly string[] | undefined,
  cloud?: readonly [Cloud, Cloud | undefined],
): Promise<void> => {
  const known = browsers === undefined ? REPLICATION : BROWSER_CHECKS;
  const names =
    list(values.workloads) ??
    known.filter((name) => cloud === undefined || LOCAL_HOP[name] === undefined);
  const unknown = names.filter(
    (name) =>
      !known.includes(name) &&
      !NAMED.includes(name) &&
      (browsers !== undefined || !TYPISTS.test(name)),
  );
  if (unknown.length > 0) {
    throw new Error(`unknown workloads ${unknown.join(", ")}; one of ${known.join(", ")}`);
  }
  const hopped = cloud === undefined ? [] : names.filter((name) => LOCAL_HOP[name] !== undefined);
  if (hopped.length > 0)
    throw new Error(
      `a cloud preview cannot run ${hopped.map((name) => `${name}: ${LOCAL_HOP[name]}`).join("; ")}; run it with --venue backend`,
    );
  const strange = browsers?.filter((browser) => browser !== "chromium" && browser !== "webkit");
  if (strange !== undefined && strange.length > 0)
    throw new Error(`browser devices run in chromium or webkit, not ${strange.join(", ")}`);
  const relay = browsers !== undefined && names.includes("shared") ? await relayVenue() : undefined;
  const built: Record<string, string> =
    browsers === undefined
      ? { CONVEX_EMBEDDED_NATIVE: await nodeBuild(heap) }
      : {
          EMBEDDED_CHECKS_PAGE: await pageBuild(),
        };
  // The devices' stores are this race's alone: another race of the checkout beside it never
  // removes a store a device still reopens.
  const stores = mkdtempSync(join(tmpdir(), "bench-replication-"));
  const before = Monitor.others(ours);
  const functions = at(prefix, "backend.functions.jsonl");
  const plainFunctions = at(prefix, "backend.plain.functions.jsonl");
  rmSync(functions, { force: true });
  rmSync(plainFunctions, { force: true });
  const red: string[] = [];
  const written: string[] = [];
  const windows: Window[] = [];
  const spans: Span[] = [];
  let counted = new Map<string, Record<string, number>>();
  const unchanged = new Map<string, number>();
  let marks = { marks: 0, fields: 0, gapped: 0 };
  const [backend, plain] =
    cloud ??
    ([
      await Backend.open(`bench-${process.pid}`, workspace.bin("convex"), workspace.package),
      undefined,
    ] as const);
  let project: string | undefined;
  let plainProject: string | undefined;
  const demo =
    browsers !== undefined &&
    (names.includes("session") || names.includes("editor") || names.includes("drafts"))
      ? await demoVenue()
      : undefined;
  const foreign =
    names.includes("foreign") && cloud === undefined ? await foreignVenue() : undefined;
  try {
    project = await deploy(backend);
    if (relay !== undefined)
      await workspace.must(
        workspace.bin("convex"),
        ["env", "set", "CONVEX_EMBEDDED_RELAYS", relay.tap.url],
        { cwd: project, env: workspace.environment(backend.env) },
      );
    if (plain !== undefined) plainProject = await deploy(plain);
    const empty = join(project, "empty.zip");
    writeFileSync(empty, EMPTY_ZIP);
    // Without `--history` the CLI drops its first poll's entries, a check's mark among them.
    const logs = LogTail.open(
      workspace.bin("convex"),
      ["logs", "--jsonl", "--success", "--history"],
      { cwd: project, env: workspace.environment(backend.env) },
      functions,
    );
    const plainLogs =
      plain === undefined || plainProject === undefined
        ? undefined
        : LogTail.open(
            workspace.bin("convex"),
            ["logs", "--jsonl", "--success", "--history"],
            { cwd: plainProject, env: workspace.environment(plain.env) },
            plainFunctions,
          );
    try {
      const env = workspace.environment({
        ...flags({
          EMBEDDED_LINEAR_OPERATIONS: values.operations,
          EMBEDDED_LINEAR_HEAP: heap ? "1" : undefined,
        }),
        ...built,
        EMBEDDED_LINEAR_STORES: stores,
        EMBEDDED_BENCH_URL: backend.url,
        ...(plain === undefined ? {} : { EMBEDDED_BENCH_PLAIN_URL: plain.url }),
        // The `reset` check writes a component table as an operator does, `convex import`
        // against this backend.
        ...backend.env,
        EMBEDDED_BENCH_PROJECT: project,
        EMBEDDED_BENCH_CONVEX: workspace.bin("convex"),
        EMBEDDED_BENCH_EMPTY: empty,
        ...demo?.env,
        ...foreign?.env,
        ...(cloud?.[1] !== undefined && names.includes("foreign")
          ? { EMBEDDED_BENCH_FOREIGN_URL: cloud[1].url }
          : {}),
      });
      // The checks `restart` and `resumed` ask for the backend's restart over its channel, answered
      // once the backend answers again.
      const message = (sent: unknown, answer: (reply: Json) => void): void => {
        if (record(sent) && sent.relayed === true) {
          answer({ relayed: relay === undefined ? null : { ...relay.tap.tapped } });
          return;
        }
        if (!record(sent) || sent.restart !== true) return;
        if (!(backend instanceof Backend)) {
          console.error(`a cloud deployment does not restart: ${backend.url}`);
          answer({ restarted: false });
          return;
        }
        void backend.restart().then(
          () => answer({ restarted: true }),
          (error: unknown) => {
            console.error(`the backend did not restart: ${String(error)}`);
            answer({ restarted: false });
          },
        );
      };
      for (const scale of scales) {
        for (const workload of names) {
          for (const host of browsers ?? [runtime]) {
            const from = nanoseconds();
            const started = Date.now() / 1000;
            const deduplicated =
              backend instanceof Backend ? await backend.metric(DEDUPLICATED) : undefined;
            /** Whether the devices are this race's runtime's processes, not browser pages. */
            const native = browsers === undefined;
            const check =
              CHECKS.includes(workload) ||
              NAMED.includes(workload) ||
              TYPISTS.test(workload) ||
              !native;
            const out = native ? prefix : `${prefix}.${host}`;
            const report = at(out, `backend.${scale}.${workload}.json`);
            rmSync(report, { force: true });
            const runner =
              workload === "revisions" ? "revisions.mjs" : check ? "checks.mjs" : "replication.mjs";
            const code = await workspace.run(
              native ? runtime : "node",
              [join(nodeRunners(), runner)],
              {
                cwd: workspace.package,
                env: {
                  ...env,
                  ...(native ? {} : { EMBEDDED_CHECKS_BROWSER: host }),
                  EMBEDDED_LINEAR_OUT: out,
                  EMBEDDED_LINEAR_SCALES: String(scale),
                  EMBEDDED_LINEAR_PHASE: workload,
                },
                message,
                tails: plainLogs === undefined ? [logs] : [logs, plainLogs],
              },
            );
            const name = native ? `${scale} ${workload}` : `${scale} ${host} ${workload}`;
            if (backend instanceof Backend && deduplicated !== undefined) {
              const reran = (await backend.metric(DEDUPLICATED)) - deduplicated;
              if (reran >= 0) unchanged.set(name, reran);
            }
            if (code !== 0 && !check) throw new Error(`the ${name} workload exited ${code}`);
            if (code !== 0) red.push(name);
            const [first, last] = timed(report, [started, Date.now() / 1000]);
            windows.push({ name, first, last }, ...phased(report, name));
            spans.push({ name, from, to: nanoseconds() });
            written.push(report);
          }
        }
      }
    } finally {
      // The CLI streams what the backend logged; the last runs' lines land meanwhile.
      await new Promise((done) => setTimeout(done, Functions.SETTLE_MS));
      await logs.close();
      await plainLogs?.close();
    }
  } finally {
    if (project !== undefined) rmSync(project, { recursive: true, force: true });
    if (plainProject !== undefined) rmSync(plainProject, { recursive: true, force: true });
    await demo?.close();
    await foreign?.close();
    relay?.close();
    if (backend instanceof Backend) {
      await backend.stop();
      try {
        counted = revisions(backend.database, spans);
        marks = gaps(backend.database);
      } finally {
        await backend.close();
      }
    }
    rmSync(stores, { recursive: true, force: true });
  }
  writeFileSync(at(prefix, "backend.marks.json"), JSON.stringify(marks, null, 2));
  if (marks.marks > 0) console.log(`search marks: ${JSON.stringify(marks)}`);
  if (marks.gapped > 0) red.push("search marks");
  const stats = new Functions(functions, windows, counted, unchanged);
  writeFileSync(at(prefix, "backend.functions.json"), JSON.stringify(stats.report(), null, 2));
  // A browser check's row is its parent process's, which drives the devices and measures none.
  if (browsers === undefined) {
    writeFileSync(
      at(prefix, "backend.json"),
      JSON.stringify(
        { browser: runtime, rows: written.flatMap((path) => records(load(path)?.rows)) },
        null,
        2,
      ),
    );
    show(prefix, "backend");
  }
  console.log(stats.table().text);
  for (const table of stats.health()) if (table.rows.length > 0) console.log(table.text);
  const verdicts = new Verdicts(written, stats, red);
  if (verdicts.rows.length > 0 || verdicts.silent.length > 0) console.log(verdicts.table().text);
  for (const gate of verdicts.gates) console.log(gate);
  quiet(before);
  if (red.length > 0) fail(`the product checks are red: ${red.join(", ")}`, verdicts.failures);
};

/**
 * Hold the order-independent fold to its laws and its two ports to one output: the Rust gate
 * folds every causal order alike, filters to exactly a frontier's fold and refuses exactly the
 * closure of its roots at `n` and `10n` with 2, 3 and 10 writers, typing at a text's and a list's
 * end and front costs one log factor at `n` and `10n`, a rich text replayed from its log at `n`
 * and `10n` with 2 and 8 writers reaches its writers' one view (its resident bytes, allocations and
 * parts a report), its log spelled named reads back closed and folds to that view in log and
 * arrival order and spells alike in both ports (its row bytes a report), one record reaching a
 * text in each of `n` and `10n` list items costs one log factor in bytes and blocks an op, every
 * line of each trace both ports replay must match, and a text's seed read in parts from the
 * component's pages joins to the engine's encode byte for byte (`bench/walker/parts.ts`).
 */
const foldParity = async (runner: string, prefix: string): Promise<number> => {
  const harness = join(workspace.target, "release/bench");
  const gate = workspace.outcome(harness, ["merge", "fold", "gate", "2000", "2", "3", "10"]);
  writeFileSync(at(prefix, "fold-gate.jsonl"), gate.output);
  console.log(gate.output.trim());
  const typing = workspace.read(harness, ["merge", "fold", "typing", "2000"]);
  writeFileSync(at(prefix, "fold-typing.jsonl"), typing);
  console.log(typing.trim());
  const resident = workspace.outcome(harness, ["merge", "resident", "2000"]);
  writeFileSync(at(prefix, "fold-resident.jsonl"), resident.output);
  console.log(resident.output.trim());
  const reach = workspace.outcome(harness, ["merge", "reach", "800"]);
  writeFileSync(at(prefix, "fold-reach.jsonl"), reach.output);
  console.log(reach.output.trim());
  const folder = join(workspace.scratch, "folds");
  mkdirSync(folder, { recursive: true });
  const spelled = join(folder, "named-rows.json");
  const named = workspace.outcome(harness, ["merge", "named", "2000", spelled]);
  writeFileSync(at(prefix, "named.jsonl"), named.output);
  console.log(named.output.trim());
  const ported = workspace.outcome("node", ["--no-warnings", runner, "named", spelled]);
  console.log(ported.output.trim());
  const seeded = workspace.outcome(harness, ["merge", "seed", "gate", "4", "300", folder]);
  writeFileSync(at(prefix, "seed-gate.jsonl"), seeded.output);
  console.log(seeded.output.trim());
  const parted = workspace.outcome("node", ["--no-warnings", runner, "parts", "2000"]);
  writeFileSync(at(prefix, "parts-gate.jsonl"), parted.output);
  console.log(parted.output.trim());
  const paths = Folds.TRACES.map(([seed, steps, writers, purged]) => {
    const trace = join(folder, `fold-${seed}-${steps}-${writers}${purged ? "-purged" : ""}.json`);
    if (!existsSync(trace))
      workspace.read(harness, [
        "merge",
        "fold",
        "trace",
        String(seed),
        String(steps),
        String(writers),
        trace,
        ...(purged ? ["purged"] : []),
      ]);
    return trace;
  });
  const standing = join(folder, "fold-dependents.json");
  workspace.read(harness, ["merge", "fold", "dependents", standing]);
  paths.push(standing);
  const unwritten = join(folder, "fold-unwritten.json");
  workspace.read(harness, ["merge", "fold", "unwritten", unwritten]);
  paths.push(unwritten);
  const cleared = join(folder, "fold-cleared.json");
  workspace.read(harness, ["merge", "fold", "cleared", cleared]);
  paths.push(cleared);
  const emptied = join(folder, "fold-emptied.json");
  workspace.read(harness, ["merge", "fold", "emptied", emptied]);
  paths.push(emptied);
  const enclosed = join(folder, "fold-enclosed.json");
  workspace.read(harness, ["merge", "fold", "enclosed", enclosed]);
  paths.push(enclosed);
  const marked = join(folder, "fold-marks.json");
  workspace.read(harness, ["merge", "fold", "marks", marked]);
  paths.push(marked);
  const cycles = join(folder, "fold-cycles.json");
  workspace.read(harness, ["merge", "fold", "trace", "3", "600", "3", cycles, "cycles"]);
  paths.push(cycles);
  const floored = join(folder, "fold-seeded.json");
  workspace.read(harness, ["merge", "fold", "trace", "3", "1200", "3", floored, "seeded"]);
  paths.push(floored, join(folder, "seed-text.json"), join(folder, "seed-rich.json"));
  const reopened = join(folder, "fold-reopened.json");
  workspace.read(harness, ["merge", "fold", "trace", "5", "1200", "3", reopened, "reopened"]);
  paths.push(reopened);
  const [rust, typescript] = await Promise.all([
    workspace.capture(harness, ["merge", "fold", "replay", ...paths], {}, false),
    workspace.capture("node", [runner, "fold", "replay", ...paths], {}, false),
  ]);
  writeFileSync(at(prefix, "fold.txt"), rust);
  const folds = new Folds(rust, typescript);
  console.log(folds.table().text);
  fail("the fold's ports part", folds.failures);
  return (
    [gate.code, resident.code, reach.code, named.code, ported.code, seeded.code, parted.code].find(
      (code) => code !== 0,
    ) ?? 0
  );
};

/**
 * The chunk core's gates and its two ports' parity (`crates/bench/src/merge/chunk.rs`,
 * `bench/walker/chunk.ts`): the adversarial search and its control, the marks search and its
 * three controls, the hostile span, a mark's documents a check, typing's and build2's containers'
 * documents a check and a fold, the lists search and its key control and build2's lists'
 * documents an op in Rust (their chunk bytes a report), the trees' and the keyed values' searches,
 * controls and documents an op, every kind's render and diff through its field's containers, then
 * the searches, their controls, the hostile span, the codec's fixtures, the lists, trees, keyed
 * and kinds searches in both ports, line for line. Answers each red gate and
 * each line the ports part on.
 */
const chunkParity = async (runner: string, prefix: string): Promise<string[]> => {
  const harness = join(workspace.target, "release/bench");
  const red: string[] = [];
  for (const args of [
    ["search", "500"],
    ["search", "200", "control"],
    ["marks", "500"],
    ["marks", "200", "untranslated"],
    ["marks", "200", "positional"],
    ["marks", "200", "reverse"],
    ["hostile"],
    ["ahead"],
    ["markcost"],
    ["typing"],
    ["containers"],
    ["lists", "500"],
    ["lists", "200", "key"],
    ["listcost"],
    ["trees", "300"],
    ["trees", "100", "cycles"],
    ["treecost"],
    ["keyed", "300"],
    ["keyed", "100", "unordered"],
    ["keyedcost"],
    ["keyedhostile"],
    ["kinds", "100"],
    ["held"],
    ["held", "kinds"],
    ["held", "runs"],
    ["held", "late"],
    ["held", "release"],
    ["held", "collide"],
    ["held", "hot"],
  ]) {
    const ran = workspace.outcome(harness, ["merge", "chunk", ...args]);
    writeFileSync(at(prefix, `chunk-${args.join("-")}.jsonl`), ran.output);
    console.log(ran.output.trim());
    if (ran.code !== 0) red.push(`chunk ${args.join(" ")} exited ${ran.code}`);
  }
  for (const args of [
    ["search", "100"],
    ["search", "50", "control"],
    ["marks", "100"],
    ["marks", "50", "untranslated"],
    ["marks", "50", "positional"],
    ["marks", "50", "reverse"],
    ["hostile"],
    ["ahead"],
    ["codec"],
    ["lists", "100"],
    ["lists", "50", "key"],
    ["trees", "100"],
    ["keyed", "100"],
    ["keyed", "50", "unordered"],
    ["keyedhostile"],
    ["kinds", "30"],
  ]) {
    const [rust, typescript] = await Promise.all([
      workspace.capture(harness, ["merge", "chunk", ...args], {}, false),
      workspace.capture("node", [runner, "chunk", ...args], {}, false),
    ]);
    const ours = rust.trim().split("\n");
    const theirs = typescript.trim().split("\n");
    for (let index = 0; index < Math.max(ours.length, theirs.length); index++) {
      const [a, b] = [ours[index], theirs[index]];
      if (
        a === undefined ||
        b === undefined ||
        JSON.stringify(JSON.parse(a)) !== JSON.stringify(JSON.parse(b))
      )
        red.push(`chunk ${args.join(" ")} line ${index + 1}: rust ${a} typescript ${b}`);
    }
  }
  return [...red, ...registerParity(runner, harness, prefix)];
};

/** A canonical spelling of `value`: every object's keys in order. */
const canonical = (value: unknown): string =>
  Array.isArray(value)
    ? `[${value.map(canonical).join(",")}]`
    : record(value)
      ? `{${Object.keys(value)
          .sort()
          .map((key) => `${JSON.stringify(key)}:${canonical(value[key])}`)
          .join(",")}}`
      : JSON.stringify(value);

/** What the ports print of an oracle line: its folds, without its checks of the input. */
const folds = (line: unknown): string =>
  canonical(
    record(line)
      ? {
          name: line.name,
          devices: line.devices,
          orders: records(line.orders).map(({ commit, deployment, rank }) => ({
            commit,
            deployment,
            rank,
          })),
        }
      : line,
  );

/** The names a fixture record's ops write, each spelled without its closing bracket, and whether
 * the op strips every name it opens. */
const written = (held: Json): [boolean, string][] =>
  (Array.isArray(held.ops) ? held.ops : []).flatMap((op: unknown) =>
    Array.isArray(op) ? [[op[0] === "strip", JSON.stringify(op[1]).slice(0, -1)]] : [],
  );

/** Whether two fixture records write one name: one's op names it, or strips a name the other's
 * names. */
const touch = (a: Json, b: Json): boolean => {
  const opens = (prefix: string, name: string): boolean =>
    name.startsWith(prefix) && name.slice(prefix.length).startsWith(",");
  return written(a).some(([strips, name]) =>
    written(b).some(
      ([others, other]) =>
        name === other || (strips && opens(name, other)) || (others && opens(other, name)),
    ),
  );
};

/**
 * The keyed register's parity with its Lean model (`lean/Main.lean`): `lake exe register`, the
 * Rust core (`crates/bench/src/merge/chunk/oracle.rs`) and the TypeScript core
 * (`bench/walker/chunkoracle.ts`) fold each fixture's sequences the keyed register covers, line
 * for line, and each port's `plain` control, every record unframed, must part from the oracle.
 * The fixtures are `lean/fixtures` and the oracle's generated `nested` sequences, strips under a
 * strip that outranks them.
 * Covered: no item name (`#`: a list's or tree's moves, which the chunk core ranks under one
 * floor an item and the model under one a field), and no two framed records of one rank without
 * the chain writing one name (the model's P2, which the outbox change's chain gives).
 */
const registerParity = (runner: string, harness: string, prefix: string): string[] => {
  const lean = join(workspace.root, "lean");
  const red: string[] = [];
  const generated = at(prefix, "register-nested-source.json");
  workspace.read("lake", ["exe", "register", "fixture", "nested", generated], { cwd: lean });
  for (const [fixture, source] of [
    ["hard", join(lean, "fixtures/hard.json")],
    ["rand", join(lean, "fixtures/rand.json")],
    ["nested", generated],
  ]) {
    const parsed: unknown = JSON.parse(readFileSync(source, "utf8"));
    const sequences = records(parsed);
    let items = 0;
    let tied = 0;
    const covered = sequences.filter((sequence) => {
      const listed = records(sequence.records);
      if (listed.some((held) => written(held).some(([, name]) => name.includes('"#"')))) {
        items += 1;
        return false;
      }
      const ranks = new Map<string, Json[]>();
      for (const held of listed)
        if (typeof held.principal === "string") {
          const rank = JSON.stringify([held.L, held.writer, held.frame]);
          ranks.set(rank, [...(ranks.get(rank) ?? []), held]);
        }
      const ties = [...ranks.values()].some((same) =>
        same.some((a, index) => same.slice(index + 1).some((b) => touch(a, b))),
      );
      tied += Number(ties);
      return !ties;
    });
    const orders = covered.reduce(
      (sum, sequence) => sum + (Array.isArray(sequence.orders) ? sequence.orders.length : 0),
      0,
    );
    const path = at(prefix, `register-${fixture}.json`);
    writeFileSync(path, JSON.stringify(covered));
    const lines = (output: string): string[] =>
      output
        .trim()
        .split("\n")
        .map((line) => canonical(JSON.parse(line)));
    const ours = workspace
      .read("lake", ["exe", "register", path], { cwd: lean })
      .trim()
      .split("\n")
      .map((line) => folds(JSON.parse(line)));
    for (const [port, program, args] of [
      ["rust", harness, ["merge", "chunk", "oracle", path]],
      ["typescript", "node", [runner, "chunk", "oracle", path]],
    ] as const) {
      const theirs = lines(workspace.read(program, args));
      let parted = 0;
      for (let index = 0; index < Math.max(ours.length, theirs.length); index++) {
        const [a, b] = [ours[index], theirs[index]];
        if (a === b) continue;
        parted += 1;
        red.push(`register ${fixture} ${port} line ${index + 1}: lean ${a} ${port} ${b}`);
      }
      const plain = lines(workspace.read(program, [...args, "plain"]));
      const controlled = plain.filter((line, index) => line !== ours[index]).length;
      if (controlled === 0)
        red.push(`register ${fixture} ${port}: the plain control parted from no line`);
      console.log(
        JSON.stringify({
          register: fixture,
          port,
          sequences: sequences.length,
          covered: covered.length,
          items,
          tied,
          orders,
          parted,
          plainParted: controlled,
        }),
      );
    }
  }
  return red;
};

/**
 * Editing traces through the device's held text natively (`crates/bench/src/merge/race.rs`), then
 * the fold and chunk parity between the Rust and TypeScript ports.
 */
const mergeRace = async (prefix: string): Promise<void> => {
  const named = await traces(join(workspace.scratch, "traces"), list(values.traces) ?? SEQUENTIAL);
  const before = Monitor.others(ours);
  await workspace.cargo("-p", "bench", "--release");
  await workspace.must(join(workspace.target, "release/bench"), [
    "merge",
    "race",
    at(prefix, "native.json"),
    ...named,
  ]);
  await workspace.must(workspace.vp, ["build", "--config", "bench/walker.config.ts"], {
    cwd: workspace.package,
  });
  const runner = join(workspace.package, "node_modules/.cache/walker-build/walker.mjs");
  const gated = await foldParity(runner, prefix);
  const chunked = await chunkParity(runner, prefix);
  const table = mergeTable(at(prefix, "native.json"));
  if (table === undefined) throw new Error("the merge race wrote no report");
  console.log(table.text);
  quiet(before);
  fail("the chunk core's gates or parity are red", chunked);
  fail(
    "the fold's gate is red",
    gated === 0 ? [] : [at(prefix, "fold-gate.jsonl"), at(prefix, "seed-gate.jsonl")],
  );
};

/**
 * Every scale gate, each a measure of the one bench binary (`crates/bench`) run in turn: the
 * device store's, the engine's in Rust (kinds, and the cost laws of the chunk core and the
 * fold) and TypeScript (walker), the LSM's, the replication driver's, the core's over the bench
 * application's pack, and the carried snapshots' block unpacked by `lz4_flex`. One table; any red
 * gate, or a harness that broke, fails the bench. Each harness's temporary directory is the race's
 * own: the harnesses name their stores by gate alone, so two runs sharing one (a lane's beside the
 * race) write into each other's stores.
 */
const scaleRace = async (prefix: string): Promise<void> => {
  const before = Monitor.others(ours);
  await workspace.cargo("-p", "bench", "--release", "--features", "device");
  // The bench application's pack, which the packer writes beside its functions.
  await deviceArtifacts();
  await workspace.must(workspace.vp, ["build", "--config", "bench/node.config.ts"], {
    cwd: workspace.package,
  });
  const pack = join(workspace.package, "bench/linear/convex/_embedded/contract.pack");
  await workspace.must(workspace.vp, ["build", "--config", "bench/walker.config.ts"], {
    cwd: workspace.package,
  });
  const walker = join(workspace.package, "node_modules/.cache/walker-build/walker.mjs");
  const stores = mkdtempSync(join(workspace.scratch, "scale-"));
  const temporary = join(stores, "temporary");
  mkdirSync(temporary);
  await workspace.must("node", ["--no-warnings", walker, "block", stores]);
  const bench = join(workspace.target, "release/bench");
  const runs = [
    ["device scale", bench, ["scale", "store", stores]],
    ["store cipher", bench, ["scale", "cipher", stores]],
    ["device fields", bench, ["scale", "fielded", join(stores, "fielded")]],
    ["device field log", bench, ["scale", "fold", join(stores, "fold")]],
    ["device peer fields", bench, ["scale", "peered", join(stores, "peered")]],
    ["device rich feed", bench, ["scale", "rich", stores]],
    ["search scale", bench, ["scale", "search", stores]],
    ["index order", bench, ["scale", "order", stores]],
    ["kinds scale", bench, ["scale", "engine"]],
    ["chunk laws", bench, ["merge", "chunk", "laws"]],
    ["fold laws", bench, ["merge", "fold", "laws"]],
    ["seal scale", bench, ["scale", "seal"]],
    ["lsm scale", bench, ["scale", "lsm"]],
    ["outbox scale", bench, ["scale", "outbox"]],
    ["driver scale", bench, ["scale", "driver"]],
    ["counter limit", bench, ["scale", "counter", join(stores, "counter")]],
    ["tick scale", bench, ["scale", "tick"]],
    ["host scale", bench, ["scale", "host"]],
    ["core scale", bench, ["scale", "device", pack, join(stores, "core")]],
    ["core auth switch", bench, ["scale", "auth", pack, join(stores, "auth")]],
    ["core failover", bench, ["scale", "failover", join(stores, "failover")]],
    ["core carry", bench, ["scale", "carry", pack, join(stores, "carry")]],
    ["core hosted schedule", bench, ["scale", "schedule", pack, join(stores, "schedule")]],
    ["core pack signatures", bench, ["scale", "sign", pack, join(stores, "sign")]],
    ["core fresh install", bench, ["scale", "fresh", pack, join(stores, "fresh")]],
    ["core page keystroke", bench, ["scale", "typing", pack, join(stores, "typing")]],
    ["core taken host", bench, ["scale", "taken", pack, join(stores, "taken")]],
    ["core rewound undo", bench, ["scale", "rolled", pack, join(stores, "rolled")]],
    ["core sliding watch", bench, ["scale", "slid", pack, join(stores, "slid")]],
    ["core refused watch", bench, ["scale", "masked", pack, join(stores, "masked")]],
    ["core list after delete", bench, ["scale", "deleted", pack, join(stores, "deleted")]],
    ["core dormant page", bench, ["scale", "dormant", pack, join(stores, "dormant")]],
    ["core withheld revision", bench, ["scale", "revised", pack, join(stores, "revised")]],
    ["core sealed pages", bench, ["scale", "stand", pack, join(stores, "stand")]],
    ["core identity pause", bench, ["scale", "entered", pack, join(stores, "entered")]],
    ["core directory members", bench, ["scale", "members", pack, join(stores, "members")]],
    ["core wrong answers", bench, ["scale", "found", pack, join(stores, "found")]],
    ["core unrelated writes", bench, ["scale", "watched", pack, join(stores, "watched")]],
    ["walker scale", "node", ["--no-warnings", walker, "scale"]],
    ["walker publish", "node", ["--no-warnings", walker, "publish"]],
    ["walker shells", "node", ["--no-warnings", walker, "shells"]],
    ["walker known", "node", ["--no-warnings", walker, "known"]],
    ["walker split", "node", ["--no-warnings", walker, "split"]],
    ["walker addressed", "node", ["--no-warnings", walker, "addressed"]],
    ["walker bound", "node", ["--no-warnings", walker, "bound"]],
    ["walker seats", "node", ["--no-warnings", walker, "seats"]],
    ["walker sliced", "node", ["--no-warnings", walker, "sliced"]],
    ["walker prepared", "node", ["--no-warnings", walker, "prepared"]],
    ["walker finds", "node", ["--no-warnings", walker, "finds"]],
    ["walker collected", "node", ["--no-warnings", walker, "collected"]],
    ["walker backlog", "node", ["--no-warnings", walker, "backlog"]],
    ["walker written", "node", ["--no-warnings", walker, "written"]],
    ["walker runs", "node", ["--no-warnings", walker, "runs"]],
    ["walker caught", "node", ["--no-warnings", walker, "caught"]],
    ["walker pushing", "node", ["--no-warnings", walker, "pushing"]],
    ["walker walk", "node", ["--no-warnings", walker, "walk"]],
    ["walker walk parity", "node", ["--no-warnings", walker, "walkparity"]],
    ["walker unplaced", "node", ["--no-warnings", walker, "unplaced"]],
    ["walker hosted", "node", ["--no-warnings", walker, "hosted"]],
    ["walker dots", "node", ["--no-warnings", walker, "dots"]],
    ["walker located", "node", ["--no-warnings", walker, "located"]],
    ["walker clones", "node", ["--no-warnings", walker, "clones"]],
    ["walker posts", "node", ["--no-warnings", walker, "posts"]],
    ["walker authswitch", "node", ["--no-warnings", walker, "authswitch"]],
    ["walker failover", "node", ["--no-warnings", walker, "failover"]],
    ["walker carry", "node", ["--no-warnings", walker, "carry"]],
    ["walker ingress", "node", ["--no-warnings", walker, "ingress"]],
    ["walker cuts", "node", ["--no-warnings", walker, "cuts"]],
    ["walker sown", "node", ["--no-warnings", walker, "sown"]],
    ["block round trip", bench, ["scale", "block", stores]],
  ] as const;
  const ran = runs.map(([harness, program, args]) => {
    console.log(`scale: ${harness}`);
    return { harness, ...workspace.outcome(program, args, { TMPDIR: temporary }) };
  });
  rmSync(stores, { recursive: true, force: true });
  const scale = new Scale(ran);
  writeFileSync(at(prefix, "scale.txt"), scale.table.text);
  console.log(scale.table.text);
  quiet(before);
  fail("scale gates are red", scale.failures);
};

/** What a device holds resident and peaks at, per store, printed by `bench memory`. */
const memoryRows = async (prefix: string): Promise<void> => {
  const before = Monitor.others(ours);
  await workspace.cargo("-p", "bench", "--release");
  const stores = mkdtempSync(join(workspace.scratch, "memory-"));
  const bench = join(workspace.target, "release/bench");
  const rows =
    workspace.read(bench, ["memory", stores]) +
    workspace.read(bench, ["memory", stores], { env: workspace.environment({ RICH: "1" }) });
  rmSync(stores, { recursive: true, force: true });
  writeFileSync(at(prefix, "memory.txt"), rows);
  console.log(rows);
  quiet(before);
};

const main = async (): Promise<void> => {
  if (values.help === true) {
    console.log(HELP);
    return;
  }
  const out = (fallback: string): string => {
    const prefix = resolve(values.out ?? join(workspace.scratch, fallback));
    mkdirSync(dirname(prefix), { recursive: true });
    return prefix;
  };
  if (values.race === "merge") {
    if (list(values.traces)?.some((name) => !(name in TRACES))) {
      throw new Error(`unknown traces; one of ${Object.keys(TRACES).join(", ")}`);
    }
    await mergeRace(out("merge"));
    return;
  }
  if (values.race === "scale") {
    await scaleRace(out("scale"));
    return;
  }
  if (values.race === "memory") {
    await memoryRows(out("memory"));
    return;
  }
  if (values.race === "ab") {
    await abRace(out("ab"));
    return;
  }
  if (values.race === "lease") {
    const addon = await nodeBuild(false);
    await workspace.must("node", [join(nodeRunners(), "lease.mjs")], {
      cwd: workspace.package,
      env: workspace.environment({
        CONVEX_EMBEDDED_NATIVE: addon,
        EMBEDDED_LEASE_OUT: out("lease.json"),
      }),
    });
    return;
  }
  if (values.race === "slot") {
    await slotRace(out("slot"));
    return;
  }
  if (values.race === "nearby") {
    await workspace.build("native");
    await workspace.cargo("-p", "bench", "--release", "--features", "endpoint");
    await workspace.build("wasm");
    await workspace.build("wasm", "--heap");
    for (const config of ["bench/nearby.config.ts", "bench/relayed.config.ts"])
      await workspace.must(workspace.vp, ["build", "--config", config], { cwd: workspace.package });
    const passed = await new NearbyCheck(
      join(workspace.target, "release/bench"),
      join(workspace.package, "node_modules/.cache/nearby-node-build/nearby.mjs"),
      join(workspace.package, "dist/native", addonTarget(), "convex-embedded.node"),
      join(workspace.package, "node_modules/.cache/relayed-build"),
      join(workspace.package, "dist/wasm"),
      join(workspace.target, "heap/wasm"),
    ).run();
    if (!passed) process.exitCode = 1;
    return;
  }
  if (values.race === "fields") {
    const [preview, ...rest] = (list(values.cloud) ?? []).map(Cloud.decode);
    if (rest.length > 0 || (values.cloud !== undefined && preview === undefined))
      throw new Error("--race fields --cloud names one preview, https://<name>.convex.cloud");
    await fieldsRace(out("fields"), preview);
    return;
  }
  if (values.race !== "linear")
    throw new Error(
      `--race is linear, merge, scale, memory, ab, fields or nearby, not ${values.race}`,
    );
  const heap = list(values.subjects)?.includes("embedded-heap") ?? false;
  if (values.host === "node" || values.host === "bun") {
    if (values.trace !== undefined)
      throw new Error(`--trace is Chromium's; drop it with --host ${values.host}`);
    if (values.venue === "backend") {
      await backendRace(
        values.host,
        out("linear"),
        numbers(values.scales) ?? [200],
        heap,
        undefined,
      );
    } else if (values.venue === "cloud") {
      const named = list(values.cloud) ?? [];
      const [ours, plain, ...rest] = named.map(Cloud.decode);
      if (
        ours === undefined ||
        (named.length > 1 && plain === undefined) ||
        rest.length > 0 ||
        ours.url === plain?.url
      )
        throw new Error(
          "--cloud names our preview, then the plain one when a workload runs controls, https://<name>.convex.cloud[,https://<name>.convex.cloud]",
        );
      await backendRace(
        values.host,
        out("linear"),
        numbers(values.scales) ?? [200],
        heap,
        undefined,
        [ours, plain],
      );
    } else if (values.venue === "device") {
      await nodeRace(values.host, out("linear"), numbers(values.scales) ?? [10_000, 100_000], heap);
    } else {
      throw new Error(`--venue is device, backend or cloud; not ${values.venue}`);
    }
    return;
  }
  if (values.host !== "browser")
    throw new Error(`--host is browser, node or bun, not ${values.host}`);
  if (values.venue === "backend") {
    await backendRace(
      "node",
      out("linear"),
      numbers(values.scales) ?? [200],
      false,
      list(values.browsers) ?? ["chromium", "webkit"],
    );
    return;
  }
  if (values.venue === "cloud") {
    const [ours, ...rest] = (list(values.cloud) ?? []).map(Cloud.decode);
    if (ours === undefined || rest.length > 0)
      throw new Error("--host browser --cloud names our preview, https://<name>.convex.cloud");
    await backendRace(
      "node",
      out("linear"),
      numbers(values.scales) ?? [200],
      false,
      list(values.browsers) ?? ["chromium", "webkit"],
      [ours, undefined],
    );
    return;
  }
  if (values.venue !== "device")
    throw new Error(`--venue is device, backend or cloud, not ${values.venue}`);
  await browserRace(out("linear"));
};

try {
  await main();
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exitCode = 1;
}
