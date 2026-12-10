/**
 * The bench's one command (`node packages/embedded/bench/run.ts --help`): the merge trace race with
 * the fold and chunk parity, the scale gates, and the product checks against a private local
 * backend. SPEC.md specifies them; each report lands under `target/bench`.
 */
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { loadavg, tmpdir } from "node:os";
import { basename, dirname, join, relative, resolve } from "node:path";
import { createInterface } from "node:readline";
import { parseArgs } from "node:util";

import { ConvexClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import type { Paged } from "../../../docs/spec/fields/log.yaml";
import type { Begin, Hosted } from "../../../docs/spec/sync/reset.md";
import type { Cost as Linear } from "../../../docs/spec/principles.yaml";
import { Backend } from "../../../tools/backend.ts";
import { signingKey } from "./benchkey.ts";
import { Cloud } from "./runner/cloud.ts";
import { LogTail } from "./logtail.ts";
import { Functions, Verdicts, type Window } from "./runner/functions.ts";
import { type Json, load, record } from "./runner/json.ts";
import { Folds } from "./runner/merge.ts";
import { Monitor } from "./runner/monitor.ts";
import { NearbyCheck } from "./runner/nearby.ts";
import { type Cost, type Domain, decodeDomain, Oracle, type Port } from "./runner/oracle.ts";
import { gaps, revisions, type Span } from "./runner/machine.ts";
import { Scale } from "./runner/scale.ts";
import { Stall } from "./runner/stall.ts";
import { Tap } from "./runner/tap.ts";
import { Workspace, type Step } from "./runner/workspace.ts";

const HELP = `node packages/embedded/bench/run.ts [options]   (lists are comma-separated)

  --race merge|scale|costs|nearby|slot|trace|oracle|product
                            the fold and chunk parity of the merge engine (default),
                            every scale gate (the quadratics audit's and the G-series cost
                            laws), one table, failing on any red,
                            or costs: the fast cost rows of that table alone (core answered pushes,
                            core pushed keystroke, core spaced keystroke, core page keystroke,
                            core bounded, chunk laws, the outbox elsewhere and doubled), with the
                            same reds.json rule,
                            or two Node devices finding each other by DNS-SD and linking by
                            key, locally and through a local relay; a Chromium and a WebKit
                            device, relayed, to Node and to each other, and the browser
                            module's allocations a relayed frame (bench/runner/nearby.ts),
                            or the device key's secret slot on --host node, bun or browser
                            (bench/slot: an open, a clear, a reopen, a second principal
                            and two deployments),
                            or one domain's trace: the Lean oracle draws it, its ports print
                            their lines for it at --n and 10x, line for line against the oracle's,
                            or the whole-field oracle: --n generated histories from --seed run
                            on the chunked component, held to a plain-Convex model, each failure
                            class shrunk and printed with its replay (bench/oracle), and the
                            same histories on the device's real held state, its store crashed
                            and reopened, held to the Lean token model (bench-store twin),
                            and two principals' real cores sharing a room over that deployment
                            (bench-core scale paired), one room's streams over real keys and
                            a store and its overlay (bench-peer rooms all, fingers), and the
                            sealer's rooms (bench-core scale rooms);
                            then on each side the growth sweep, the quadratic gate: each size
                            axis grown tenfold alone, red where an operation's counted work a
                            unit grows more than twofold (bench/oracle/growth.ts),
                            or the product checks: the replication workloads against a private
                            local backend or a Convex cloud preview, in Node or Bun processes or
                            on browser devices
  --domain register|staged|held|outcome|pages
                            with --race trace: the domain (staged has no port yet)
  --side deployment|device  with --race oracle: one side alone (default both)
  --n N                     with --race trace: the trace's size (default 1000 for held,
                            100 for the others); with --race oracle the histories
                            (default 300)
  --host browser|node|bun   with --race product or slot: browsers (default), or Node or Bun
                            processes on the addon
  --venue backend|cloud     with --race product: replicating with a private local backend
                            (scales are notes, default 200); in the browsers the product checks
                            run on browser devices; cloud: the backend venue's workloads on
                            Convex cloud previews, but those that dial a local hop or restart
                            the backend
  --cloud URL[,URL]         with --venue cloud and --host node: the preview our application runs
                            on, then the one plain Convex's controls run on (for a workload that
                            runs them), each deployed first; with --host browser our preview alone
  --scales N,...            the product checks' notes
  --operations N            reads and writes per workload (default 200)
  --seed N                  with --race trace the trace's seed, with --race oracle the first
                            history's (default 1)
  --browsers B,...          chromium, webkit (default chromium,webkit)
  --workloads W,...         with --race product: the replication workloads and product checks
                            (converge, kinds, drain-text, ..., typists-N[-fields-F]), in the
                            browsers converge, offline, failover, carried, reload, unlanded, logs,
                            restart, settled, handshake, shared
  --out PREFIX              report prefix (default target/bench/<race>)`;

// The product checks (bench/checks.ts), and beside them any `typists-N` or `typists-N-fields-F`.
const CHECKS = [
  "converge",
  "converge-edit",
  "nest",
  "drain",
  "drain-text",
  "late",
  "hosted",
  "kinds",
  "kinds-typed",
  "drain-kinds",
  "revisions",
  "search",
  "search-hosted",
  "batched",
  "ties",
  "files",
  "forged",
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
  "sealedpeer",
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
  "shared",
];
const REPLICATION = [...CHECKS];
// The workloads a cloud preview cannot run: each restarts the backend, which a deployment does not.
const RESTARTS = "it restarts the backend";
const LOCAL_HOP: Record<string, string> = {
  resumed: RESTARTS,
  restart: RESTARTS,
};
const workspace = new Workspace();
const ours = new Map<number, string>();

const { values } = parseArgs({
  options: {
    race: { type: "string", default: "merge" },
    host: { type: "string", default: "browser" },
    venue: { type: "string", default: "backend" },
    cloud: { type: "string" },
    scales: { type: "string" },
    operations: { type: "string" },
    seed: { type: "string" },
    domain: { type: "string" },
    side: { type: "string" },
    n: { type: "string" },
    browsers: { type: "string" },
    workloads: { type: "string" },
    out: { type: "string" },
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

const fail = (what: string, failures: readonly string[]): void => {
  if (failures.length > 0) throw new Error(`${what}:\n${failures.join("\n")}`);
};

/** The pack compiler and ICU data the race's application build and every device it opens need. */
const deviceArtifacts = async (): Promise<void> => {
  await workspace.build("packer");
  await workspace.build("icu");
};

/** Build what a Node race loads: the package, the addon, and the race's own Node build. */
const nodeBuild = async (): Promise<string> => {
  await workspace.must(workspace.vp, ["pack"], { cwd: workspace.package });
  await workspace.build("native");
  await deviceArtifacts();
  await workspace.must(workspace.vp, ["build", "--config", "bench/node.config.ts"], {
    cwd: workspace.package,
  });
  return join(workspace.package, "../platforms", addonTarget(), "convex-embedded.node");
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
  const addon = await nodeBuild();
  await workspace.must(runtime, [join(nodeRunners(), "slot.mjs")], {
    cwd: workspace.package,
    env: workspace.environment({
      CONVEX_EMBEDDED_NATIVE: addon,
      EMBEDDED_SLOT_OUT: at(prefix, `${runtime}.json`),
    }),
  });
};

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

/**
 * A deploy that rotated the wire contract leaves the component holding the state an earlier run
 * wrote under the older one, which the first hosted write would reset in its own transaction
 * ({@link Hosted}), its slices inside that workload's window: the reset is begun here, as a
 * device's `reset` begins it ({@link Begin}), and waited for until the stamp reads current, a
 * stalled slice rescheduled.
 */
const current = async (url: string, stall: Stall, signal: AbortSignal): Promise<void> => {
  const live = new ConvexClient(url);
  const reset = makeFunctionReference<"mutation">("sequencer:reset");
  try {
    await new Promise<void>((done, failed) => {
      signal.addEventListener("abort", () => failed(signal.reason), { once: true });
      live.mutation(reset, {}).then(() => {
        stall.enter("current: standing");
        const stop = live.onUpdate(
          makeFunctionReference<"query">("sequencer:standing"),
          {},
          (standing) => {
            stall.see(String(standing));
            if (standing === "current" || standing === "unsealed") {
              stop();
              done();
            } else if (standing === "stalled") live.mutation(reset, {}).catch(failed);
          },
          failed,
        );
      }, failed);
    });
  } finally {
    await live.close();
  }
};

const deploy = async (
  backend: Backend | Cloud,
  signal: AbortSignal,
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
        signal,
      });
    } else {
      const ran = await workspace.transcript(workspace.bin("convex"), args, {
        cwd: project,
        env: workspace.environment(backend.env),
        signal,
      });
      if (ran.code !== 0 || !backend.deployed(ran.text))
        throw new Error(
          `the deploy to ${backend.url} did not land there (exit ${ran.code}):\n${ran.text}`,
        );
    }
  } catch (error) {
    rmSync(project, { recursive: true, force: true });
    throw error;
  }
  return project;
};

/**
 * The relay the browser `shared` check's devices link through: a stock relay
 * (`bench-peer endpoint relay`) behind a counting hop ({@link Tap}), whose URL the deployment's
 * `CONVEX_EMBEDDED_RELAYS` names, which its directory hands each device.
 */
const relayVenue = async (): Promise<{ tap: Tap; close: () => void }> => {
  await workspace.cargo("-p", "bench-peer", "--profile", "trace");
  const relay = spawn(join(workspace.target, "trace/bench-peer"), ["endpoint", "relay"], {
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

const EMPTY_ZIP = Buffer.concat([Buffer.from([0x50, 0x4b, 0x05, 0x06]), Buffer.alloc(18)]);

/**
 * What the `foreign` check meets on a local backend: a second private backend of the bench's
 * application, whose state is its own, as another deployment a device's store was not synced with;
 * on a cloud venue the plain preview is that deployment.
 */
const foreignVenue = async (
  stall: Stall,
): Promise<{
  env: Record<string, string>;
  close: () => Promise<void>;
}> => {
  const backend = await stall.guard("foreign open", (signal) =>
    Backend.open(
      `foreign-${process.pid}`,
      workspace.bin("convex"),
      workspace.package,
      undefined,
      signal,
    ),
  );
  let project: string | undefined;
  try {
    project = await stall.guard("foreign deploy", (signal) => deploy(backend, signal));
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
  browsers: readonly string[] | undefined,
  cloud?: readonly [Cloud, Cloud | undefined],
): Promise<void> => {
  const known = browsers === undefined ? REPLICATION : BROWSER_CHECKS;
  const names =
    list(values.workloads) ??
    known.filter((name) => cloud === undefined || LOCAL_HOP[name] === undefined);
  const unknown = names.filter(
    (name) => !known.includes(name) && (browsers !== undefined || !TYPISTS.test(name)),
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
  const stall = new Stall(Number(process.env.EMBEDDED_BENCH_GUARD_MS ?? 1_200_000));
  stall.watch();
  stall.enter("build");
  const relay = browsers !== undefined && names.includes("shared") ? await relayVenue() : undefined;
  const built: Record<string, string> =
    browsers === undefined
      ? { CONVEX_EMBEDDED_NATIVE: await nodeBuild() }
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
      await stall.guard("backend open", (signal) =>
        Backend.open(
          `bench-${process.pid}`,
          workspace.bin("convex"),
          workspace.package,
          undefined,
          signal,
        ),
      ),
      undefined,
    ] as const);
  let project: string | undefined;
  let plainProject: string | undefined;
  let foreign: Awaited<ReturnType<typeof foreignVenue>> | undefined;
  try {
    if (names.includes("foreign") && cloud === undefined) foreign = await foreignVenue(stall);
    project = await stall.guard("deploy", (signal) => deploy(backend, signal));
    const deployed = project;
    await stall.guard("current", (signal) => current(backend.url, stall, signal));
    if (relay !== undefined)
      await stall.guard("env set", (signal) =>
        workspace.must(
          workspace.bin("convex"),
          ["env", "set", "CONVEX_EMBEDDED_RELAYS", relay.tap.url],
          { cwd: deployed, env: workspace.environment(backend.env), signal },
        ),
      );
    if (plain !== undefined)
      plainProject = await stall.guard("plain deploy", (signal) => deploy(plain, signal));
    stall.enter("log tails");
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
            const out = native ? prefix : `${prefix}.${host}`;
            const report = at(out, `backend.${scale}.${workload}.json`);
            rmSync(report, { force: true });
            const runner = workload === "revisions" ? "revisions.mjs" : "checks.mjs";
            const name = native ? `${scale} ${workload}` : `${scale} ${host} ${workload}`;
            stall.enter(`check ${name}`);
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
            stall.enter(`check ${name} exited ${code}`);
            if (backend instanceof Backend && deduplicated !== undefined) {
              const reran = (await backend.metric(DEDUPLICATED)) - deduplicated;
              if (reran >= 0) unchanged.set(name, reran);
            }
            if (code !== 0) red.push(name);
            const [first, last] = timed(report, [started, Date.now() / 1000]);
            windows.push({ name, first, last }, ...phased(report, name));
            spans.push({ name, from, to: nanoseconds() });
            written.push(report);
          }
        }
      }
    } finally {
      stall.enter("log tails close");
      // The CLI streams what the backend logged; the last runs' lines land meanwhile.
      await new Promise((done) => setTimeout(done, Functions.SETTLE_MS));
      await logs.close();
      await plainLogs?.close();
    }
  } finally {
    if (project !== undefined) rmSync(project, { recursive: true, force: true });
    if (plainProject !== undefined) rmSync(plainProject, { recursive: true, force: true });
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
  console.log(stats.table().text);
  for (const table of stats.health()) if (table.rows.length > 0) console.log(table.text);
  const plainStats = existsSync(plainFunctions)
    ? new Functions(plainFunctions, windows, new Map(), new Map())
    : undefined;
  const verdicts = new Verdicts(written, stats, red, plainStats);
  if (verdicts.rows.length > 0 || verdicts.silent.length > 0) console.log(verdicts.table().text);
  const costs = verdicts.costs();
  if (costs.rows.length > 0) console.log(costs.text);
  for (const gate of verdicts.gates) console.log(gate);
  quiet(before);
  if (red.length > 0) fail(`the product checks are red: ${red.join(", ")}`, verdicts.failures);
};

/**
 * Hold the order-independent fold to its laws and its two ports to one output: the Rust gate
 * folds every causal order alike, filters to exactly a frontier's fold and refuses exactly the
 * closure of its roots at `n` and `10n` with 2, 3 and 10 writers, typing at a text's and a list's
 * end and front costs one log factor at `n` and `10n`, its log spelled named reads back closed and folds to that view in log and
 * arrival order and spells alike in both ports (its row bytes a report), one record reaching a
 * text in each of `n` and `10n` list items costs one log factor in bytes and blocks an op, every
 * line of each trace both ports replay must match, and a text's seed read in parts from the
 * component's pages joins to the engine's encode byte for byte (`bench/walker/parts.ts`).
 */
const foldParity = async (runner: string, prefix: string, say: string[]): Promise<number> => {
  const harness = join(workspace.target, "trace/bench-merge");
  const folder = join(workspace.scratch, "folds");
  mkdirSync(folder, { recursive: true });
  const spelled = join(folder, "named-rows.json");
  const traced = (...rest: string[]) => workspace.job(harness, ["merge", "fold", ...rest]);
  const made = (name: string, ...rest: string[]) => {
    const path = join(folder, name);
    return { path, job: traced(...rest, path) };
  };
  const gate = workspace.job(harness, ["merge", "fold", "gate", "2000", "2", "3", "10"]);
  const parted = workspace.job("node", ["--no-warnings", runner, "parts", "2000"]);
  const seeded = workspace.job(harness, ["merge", "seed", "gate", "4", "300", folder]);
  const typing = traced("typing", "2000");
  const reach = workspace.job(harness, ["merge", "reach", "800"]);
  const named = workspace.job(harness, ["merge", "named", "2000", spelled]);
  const ported = named.then(() =>
    workspace.job("node", ["--no-warnings", runner, "named", spelled]),
  );
  const generated = Folds.TRACES.map(([seed, steps, writers, purged]) => {
    const path = join(folder, `fold-${seed}-${steps}-${writers}${purged ? "-purged" : ""}.json`);
    const job = existsSync(path)
      ? Promise.resolve({ output: "", code: 0 })
      : workspace.job(harness, [
          "merge",
          "fold",
          "trace",
          String(seed),
          String(steps),
          String(writers),
          path,
          ...(purged ? ["purged"] : []),
        ]);
    return { path, job };
  });
  const standing = made("fold-dependents.json", "dependents");
  const unwritten = made("fold-unwritten.json", "unwritten");
  const cleared = made("fold-cleared.json", "cleared");
  const emptied = made("fold-emptied.json", "emptied");
  const enclosed = made("fold-enclosed.json", "enclosed");
  const marked = made("fold-marks.json", "marks");
  const cycles = join(folder, "fold-cycles.json");
  const floored = join(folder, "fold-seeded.json");
  const reopened = join(folder, "fold-reopened.json");
  const cycled = traced("trace", "3", "600", "3", cycles, "cycles");
  const floors = traced("trace", "3", "1200", "3", floored, "seeded");
  const reopens = traced("trace", "5", "1200", "3", reopened, "reopened");
  const steady = [standing, unwritten, cleared, emptied, enclosed, marked];
  const written = await Promise.all([
    ...generated.map((each) => each.job),
    ...steady.map((each) => each.job),
    cycled,
    floors,
    reopens,
  ]);
  for (const [place, ran] of written.entries())
    if (ran.code !== 0) throw new Error(`a fold trace (${place}) exited ${ran.code}`);
  const gated = await gate;
  writeFileSync(at(prefix, "fold-gate.jsonl"), gated.output);
  say.push(gated.output.trim());
  const typed = await typing;
  if (typed.code !== 0) throw new Error(`fold typing exited ${typed.code}`);
  writeFileSync(at(prefix, "fold-typing.jsonl"), typed.output);
  say.push(typed.output.trim());
  const reached = await reach;
  writeFileSync(at(prefix, "fold-reach.jsonl"), reached.output);
  say.push(reached.output.trim());
  const spoken = await named;
  writeFileSync(at(prefix, "named.jsonl"), spoken.output);
  say.push(spoken.output.trim());
  const nodal = await ported;
  say.push(nodal.output.trim());
  const sown = await seeded;
  writeFileSync(at(prefix, "seed-gate.jsonl"), sown.output);
  say.push(sown.output.trim());
  const parts = await parted;
  writeFileSync(at(prefix, "parts-gate.jsonl"), parts.output);
  say.push(parts.output.trim());
  const paths = [
    ...generated.map((each) => each.path),
    ...steady.map((each) => each.path),
    cycles,
    floored,
    join(folder, "seed-text.json"),
    join(folder, "seed-rich.json"),
    reopened,
  ];
  const [rust, typescript] = await Promise.all([
    workspace.job(harness, ["merge", "fold", "replay", ...paths]),
    workspace.job("node", [runner, "fold", "replay", ...paths]),
  ]);
  writeFileSync(at(prefix, "fold.txt"), rust.output);
  const folds = new Folds(rust.output, typescript.output);
  say.push(folds.table().text);
  fail("the fold's ports part", folds.failures);
  return (
    [gated.code, reached.code, spoken.code, nodal.code, sown.code, parts.code].find(
      (code) => code !== 0,
    ) ?? 0
  );
};

/**
 * The chunk core's gates and its two ports' parity (`bench/merge/src/merge/chunk.rs`,
 * `bench/walker/chunk.ts`): the adversarial search, the marks search, the hostile span, a mark's documents a check, typing's and build2's containers'
 * documents a check and a fold, the lists search and build2's lists'
 * documents an op in Rust (their chunk bytes a report), the trees' and the keyed values' searches
 * and documents an op, every kind's render and diff through its field's containers, then
 * the searches, the hostile span, the codec's fixtures, the lists, trees, keyed
 * and kinds searches in both ports, line for line. Answers each red gate and
 * each line the ports part on.
 */
const chunkParity = async (runner: string, prefix: string, say: string[]): Promise<string[]> => {
  const harness = join(workspace.target, "trace/bench-merge");
  const red: string[] = [];
  const gates = [
    ["search", "500"],
    ["marks", "500"],
    ["hostile"],
    ["ahead"],
    ["markcost"],
    ["typing"],
    ["containers"],
    ["lists", "500"],
    ["listcost"],
    ["trees", "300"],
    ["treecost"],
    ["keyed", "300"],
    ["keyedcost"],
    ["keyedhostile"],
    ["kinds", "100"],
    ["held"],
    ["held", "late"],
    ["held", "release"],
    ["held", "collide"],
    ["held", "hot"],
  ];
  const parities = [
    ["search", "100"],
    ["marks", "100"],
    ["hostile"],
    ["ahead"],
    ["codec"],
    ["lists", "100"],
    ["trees", "100"],
    ["keyed", "100"],
    ["keyedhostile"],
    ["kinds", "30"],
  ];
  const ran = gates.map((args) => workspace.job(harness, ["merge", "chunk", ...args]));
  const ported = parities.map((args) => ({
    rust: workspace.job(harness, ["merge", "chunk", ...args]),
    typescript: workspace.job("node", [runner, "chunk", ...args]),
  }));
  for (const [place, args] of gates.entries()) {
    const done = await ran[place];
    if (done === undefined) continue;
    writeFileSync(at(prefix, `chunk-${args.join("-")}.jsonl`), done.output);
    say.push(done.output.trim());
    if (done.code !== 0) red.push(`chunk ${args.join(" ")} exited ${done.code}`);
  }
  for (const [place, args] of parities.entries()) {
    const both = ported[place];
    if (both === undefined) continue;
    const [rust, typescript] = await Promise.all([both.rust, both.typescript]);
    const ours = rust.output.trim().split("\n");
    const theirs = typescript.output.trim().split("\n");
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
  // The drawn trace's first sequences are the oracle's `nested` ones: strips under a strip that
  // outranks them.
  const oracle = new Oracle(workspace, "register");
  const lean = join(workspace.root, "lean");
  const drawn = at(prefix, "register-drawn-source.json");
  oracle.draw(1, 100, drawn);
  const ports = registerPorts(runner, harness);
  return [
    ...red,
    ...[
      ["hard", join(lean, "fixtures/hard.json")],
      ["rand", join(lean, "fixtures/rand.json")],
      ["drawn", drawn],
    ].flatMap(([trace = "", source = ""]) =>
      oracle
        .compare(trace, source, at(prefix, `register-${trace}.json`), ports, trace === "drawn")
        .flatMap((parity) => parity.red),
    ),
  ];
};

/** The keyed register's ports: the Rust core (`bench/merge/src/merge/chunk/oracle.rs`) and the
 * TypeScript core (`bench/walker/chunkoracle.ts`). */
const registerPorts = (runner: string, harness: string): Port[] => [
  { name: "rust", program: harness, args: ["merge", "chunk", "oracle"] },
  { name: "typescript", program: "node", args: [runner, "chunk", "oracle"] },
];

/** The held domain's port: the Rust core's held containers
 * (`bench/merge/src/merge/chunk/heldtrace.rs`). */
const heldPorts = (harness: string): Port[] => [
  { name: "rust", program: harness, args: ["merge", "chunk", "held", "trace"] },
];

/** The outcome domain's ports: the device's step (`bench/driver/src/trace.rs`) and the
 * deployment's (`bench/walker/outcome.ts`). */
const outcomePorts = (runner: string, harness: string): Port[] => [
  { name: "rust", program: harness, args: ["trace"] },
  { name: "typescript", program: "node", args: [runner, "outcome"] },
];

/** The pages domain's ports: the device's step (`bench/driver/src/pages.rs`) and the
 * deployment's (`bench/walker/pages.ts`). */
const pagesPorts = (runner: string, harness: string): Port[] => [
  { name: "rust", program: harness, args: ["pages"] },
  { name: "typescript", program: "node", args: [runner, "pages"] },
];

/** What a held landing's or placement's count per record may grow by from n to 10n ({@link Linear}): linear work
 * is flat per record, a quadratic grows tenfold. */
const growth = 1.5;

/** Each held cost a landing's or a placement's line carries, per record: its counter over its
 * records, times how many each record counts (a comparison walks two chunks). */
const heldCosts = [
  ["refolds/landed", "landingRefolds", "landings", 1],
  ["spread/landed", "spread", "landings", 1],
  ["refolds/ownRelease", "ownRefolds", "own", 1],
  ["refolds/placedRelease", "placedRefolds", "placed", 1],
  ["changed/landed", "changed", "landings", 1],
  ["resets/landed", "resets", "landings", 1],
  ["chunks/landed", "chunks", "landings", 1],
  ["walked/decoded KB", "walked", "decoded", 1 / 1024],
  ["sharing/read", "sharing", "reads", 1],
  ["folds/landed", "records", "landings", 1],
  ["rebuilt/landed", "rebuilt", "landings", 1],
  ["tightened/landed", "tightened", "landings", 1],
  ["folds/placement", "placedRecords", "placements", 1],
  ["rebuilt/placement", "placedRebuilt", "placements", 1],
  ["tightened/placement", "placedTightened", "placements", 1],
  ["bytes allocated/placement", "placedBytes", "placements", 1],
  ["blocks allocated/placement", "placedBlocks", "placements", 1],
  ["named refolds/placement", "placedNamed", "placements", 1],
  ["named refolds/landed", "named", "landings", 1],
  ["H6 naming walk/naming", "renamed", "namings", 1],
  ["bytes allocated/local write", "localBytes", "localWrites", 1],
  ["blocks allocated/local write", "localBlocks", "localWrites", 1],
] as const;

/** The deployment's chunk bound, `BOUND.bytes` in `packages/embedded/src/component/chunked/container.ts`:
 * a landing's chunks fill toward it between n and 10n, so what a landing walks and decodes grows
 * with them until they split ({@link Paged}). */
const chunkBytes = 4096;

/** What a placement provably allocates, `arch/held-floor.md`: its frame rows as counted, `readBytes`
 * for each document it read (an entry of the readers set, a key in the record's own list, and a
 * B-tree's growth over a split cycle), and each page it was the first to write since a landing
 * copied at `pageBytes` (a half-full page of `Placed`, 7 x 64 B) with the bytes its pages then grew,
 * split and copied nodes for, and each member's one-time growth of its pending tables
 * (`floorGrown`: the tables it allocated as its pending peak rose, `arch/held-floor.md`, "wfloorgrow"),
 * summed over the placements and divided by them. */
const readBytes = 80;
const pageBytes = 448;
const floorBound = 1.6;
const placedFloor = (cost: Cost): number =>
  ((cost.floorRows ?? 0) +
    readBytes * (cost.floorReads ?? 0) +
    pageBytes * (cost.floorCopies ?? 0) +
    (cost.floorPages ?? 0) +
    (cost.floorGrown ?? 0)) /
  Math.max(1, cost.placements ?? 0);

/** The held costs bounded at n and at 10n alike, per record: what a placement may allocate or hold
 * live, {@link floorBound} times its own {@link placedFloor} (H2 and H9, "floor"), and its blocks
 * (`arch/research-1126/floors.md`, H1: about 10), the
 * trace's placements running through the whole session; and what a landing walks and decodes,
 * which grows only as its chunks fill, bounded by what a full chunk holds (an item encodes to a
 * byte at least) and by two full chunks a landing (H5), while `walked/decoded KB` holds the walk
 * linear in the bytes decoded. */
const heldCeilings = [
  ["H2 bytes allocated/placement", "placedBytes", "placements", 1, "floor"],
  ["H1 blocks allocated/placement", "placedBlocks", "placements", 1, 16],
  ["H9 heap live/placement", "placedLive", "placements", 1, "floor"],
  ["H6 named refolds/naming (floor 0)", "named", "namings", 1, 0],
  ["walked/chunk", "walked", "chunks", 2, chunkBytes],
  ["decoded bytes/landed", "decoded", "landings", 1, 2 * chunkBytes],
] as const;

/** The held counters that are wrong at any count: a view or a tree's index entry apart from a
 * fold of every pending record again, and a landing that folds every record again. */
const heldWrongs = ["diverged", "entriesApart", "whole"] as const;

/**
 * Each field's held costs at n and 10n, a gate a cost per record (within {@link growth} of its
 * count at n) and one a wrong count (none at either size), and a red line for each that fails.
 */
const costGates = (
  small: ReadonlyMap<string, Cost>,
  large: ReadonlyMap<string, Cost>,
  n: number,
  red: string[],
): Json[] =>
  [...new Set([...small.keys(), ...large.keys()])].sort().flatMap((field) => {
    const gate = { item: `trace held ${field}`, n, m: 10 * n };
    const [a, b] = [small.get(field) ?? {}, large.get(field) ?? {}];
    const per = (cost: Cost, counter: string, records: string, each: number): number =>
      Math.round(((cost[counter] ?? 0) / Math.max(1, (cost[records] ?? 0) * each)) * 100) / 100;
    const costs = heldCosts.map(([name, counter, records, each]) => {
      const [at, atM] = [per(a, counter, records, each), per(b, counter, records, each)];
      const pass = atM <= at * growth + 0.05;
      if (!pass) red.push(`held trace ${field} ${name}: ${atM} at ${10 * n} against ${at} at ${n}`);
      return { ...gate, gate: name, unit: "per record", at, atM, bound: `<= ${growth}x`, pass };
    });
    const wrongs = heldWrongs.map((counter) => {
      const [at, atM] = [a[counter] ?? 0, b[counter] ?? 0];
      const pass = at === 0 && atM === 0;
      if (!pass)
        red.push(
          `held trace ${field} ${counter}: ${atM} at ${10 * n}, ${at} at ${n}, of ${b.checks ?? 0} and ${a.checks ?? 0} checks`,
        );
      return { ...gate, gate: counter, unit: "count", at, atM, bound: "0", pass };
    });
    const ceilings = heldCeilings.map(([name, counter, records, each, ceiling]) => {
      const [at, atM] = [per(a, counter, records, each), per(b, counter, records, each)];
      const [bound, boundM] =
        ceiling === "floor"
          ? [floorBound * placedFloor(a), floorBound * placedFloor(b)]
          : [ceiling, ceiling];
      const [limit, limitM] = [Math.round(bound * 100) / 100, Math.round(boundM * 100) / 100];
      const pass = at <= bound && atM <= boundM;
      if (!pass)
        red.push(
          `held trace ${field} ${name}: ${atM} at ${10 * n} (bound ${limitM}), ${at} at ${n} (bound ${limit})`,
        );
      const unit = records === "placements" ? "per placement" : "per record";
      const text =
        ceiling === "floor"
          ? `<= ${floorBound} x floor: ${limit} at ${n}, ${limitM} at ${10 * n}`
          : `<= ${ceiling}`;
      return { ...gate, gate: name, unit, at, atM, bound: text, pass };
    });
    const local = (["placedBytes", "placedBlocks"] as const).map((counter, at) => {
      const own = ["localBytes", "localBlocks"][at] ?? "";
      const [name, floor] = [at === 0 ? "bytes" : "blocks", 1.6];
      const ratio = (cost: Cost): number =>
        Math.round(
          (per(cost, counter, "placements", 1) / Math.max(1, per(cost, own, "localWrites", 1))) *
            100,
        ) / 100;
      const [x, xM] = [ratio(a), ratio(b)];
      const pass = x <= floor && xM <= floor;
      if (!pass)
        red.push(
          `held trace ${field} H1 ${name}/placement over the same write made locally: ${xM} at ${10 * n}, ${x} at ${n}`,
        );
      return {
        ...gate,
        gate: `H1 ${name}/placement over the local write`,
        unit: "ratio",
        at: x,
        atM: xM,
        bound: `<= ${floor}x`,
        pass,
      };
    });
    return [...costs, ...ceilings, ...local, ...wrongs];
  });

/**
 * One domain's trace race: the oracle draws the trace `seed` names at `n` and at `10n`, and each
 * port of the domain prints its lines for both; the diff and one gate line per port and size
 * follow, the parity's (no line parts) and the `plain` control's (some line parts), the held
 * domain's costs per landed record at n against 10n ({@link costGates}). The staged
 * domain has no port yet: its oracle's lines print alone, gated on one line a call.
 */
const traceRace = async (
  prefix: string,
  domain: Domain,
  seed: number,
  n: number,
): Promise<void> => {
  const oracle = new Oracle(workspace, domain);
  const sizes = [n, 10 * n] as const;
  const gates: Json[] = [];
  const red: string[] = [];
  if (domain === "staged") {
    const lines = sizes.map((size) => {
      const path = at(prefix, `staged-${seed}-${size}.json`);
      oracle.draw(seed, size, path);
      return oracle.lines(path);
    });
    for (const line of lines[1]) console.log(line);
    const [small, large] = lines.map((each) => each.length);
    gates.push({
      item: "trace staged",
      gate: "oracle",
      unit: "lines",
      n,
      m: 10 * n,
      at: small,
      atM: large,
      bound: "one a call",
      pass: small === n && large === 10 * n,
    });
  } else {
    const bench = domain === "outcome" || domain === "pages" ? "bench-driver" : "bench-merge";
    await workspace.cargo("-p", bench, "--profile", "trace");
    const harness = join(workspace.target, `trace/${bench}`);
    if (domain === "register" || domain === "outcome" || domain === "pages")
      await workspace.must(workspace.vp, ["build", "--config", "bench/walker.config.ts"], {
        cwd: workspace.package,
      });
    const runner = join(workspace.package, "node_modules/.cache/walker-build/walker.mjs");
    const ports =
      domain === "register"
        ? registerPorts(runner, harness)
        : domain === "outcome"
          ? outcomePorts(runner, harness)
          : domain === "pages"
            ? pagesPorts(runner, harness)
            : heldPorts(harness);
    const [small, large] = sizes.map((size) => {
      const source = at(prefix, `${domain}-source-${seed}-${size}.json`);
      oracle.draw(seed, size, source);
      return oracle.compare(
        `${seed}-${size}`,
        source,
        at(prefix, `${domain}-${seed}-${size}.json`),
        ports,
        true,
      );
    });
    for (const [index, port] of ports.entries()) {
      const [a, b] = [small[index], large[index]];
      if (a === undefined || b === undefined) continue;
      red.push(...a.red, ...b.red);
      const gate = { item: `trace ${domain}`, n, m: 10 * n };
      gates.push(
        {
          ...gate,
          gate: `${port.name} parity`,
          unit: "lines parted",
          at: a.parted,
          atM: b.parted,
          bound: "0",
          pass: a.parted === 0 && b.parted === 0,
        },
        {
          ...gate,
          gate: `${port.name} plain control`,
          unit: "lines parted",
          at: a.plainParted,
          atM: b.plainParted,
          bound: "> 0",
          pass: a.plainParted > 0 && b.plainParted > 0,
        },
      );
      if (domain === "held") gates.push(...costGates(a.costs, b.costs, n, red));
      if (domain === "register")
        gates.push({
          ...gate,
          gate: `${port.name} drawn sequences not covered`,
          unit: "sequences",
          at: a.uncovered,
          atM: b.uncovered,
          bound: "0",
          pass: a.uncovered === 0 && b.uncovered === 0,
        });
    }
  }
  const output = gates.map((gate) => `gate ${JSON.stringify(gate)}`).join("\n");
  console.log(output);
  for (const line of red) console.log(line);
  const scale = new Scale([{ harness: "oracle", output, code: 0 }]);
  writeFileSync(at(prefix, "trace.txt"), scale.table.text);
  console.log(scale.table.text);
  fail(`the ${domain} trace is red`, [...red, ...scale.failures]);
};

/** The fold and chunk parity between the Rust and TypeScript ports. */
const mergeRace = async (prefix: string): Promise<void> => {
  const before = Monitor.others(ours);
  const steps: Step[] = [];
  workspace.steps = steps;
  console.log(`load average at start: ${loadavg().join(" ")}`);
  await workspace.cargo("-p", "bench-merge", "--profile", "trace");
  await workspace.must(workspace.vp, ["build", "--config", "bench/walker.config.ts"], {
    cwd: workspace.package,
  });
  const runner = join(workspace.package, "node_modules/.cache/walker-build/walker.mjs");
  const [said, chunkSaid] = [[] as string[], [] as string[]];
  const [gated, chunked] = await Promise.all([
    foldParity(runner, prefix, said),
    chunkParity(runner, prefix, chunkSaid),
  ]);
  for (const line of [...said, ...chunkSaid]) console.log(line);
  workspace.steps = undefined;
  console.log(`load average at end: ${loadavg().join(" ")}`);
  const table = steps
    .map((step) => ({ ...step, cpu: step.user + step.system }))
    .sort((a, b) => b.cpu - a.cpu)
    .map(
      (step) =>
        `${step.cpu.toFixed(1).padStart(8)}s cpu ${(step.wall / 1000).toFixed(1).padStart(8)}s wall  ${step.name}`,
    );
  console.log(`merge race steps by cpu (user+sys; wall is noisy under load):\n${table.join("\n")}`);
  quiet(before);
  fail("the chunk core's gates or parity are red", chunked);
  fail(
    "the fold's gate is red",
    gated === 0 ? [] : [at(prefix, "fold-gate.jsonl"), at(prefix, "seed-gate.jsonl")],
  );
};

/** The scale rows `--race costs` keeps; the outbox selectors it adds run under `outbox scale`. */
const COST_ROWS: ReadonlySet<string> = new Set([
  "core answered pushes",
  "core pushed keystroke",
  "core spaced keystroke",
  "core page keystroke",
  "core bounded",
  "chunk laws",
]);

/**
 * Every scale gate, each a measure of its domain's bench binary (`bench/*`) run in turn: the
 * device store's, the engine's in Rust (kinds, and the cost laws of the chunk core and the
 * fold) and TypeScript (walker), the LSM's, the replication driver's, the core's over the bench
 * application's pack, and the carried snapshots' block unpacked by `lz4_flex`. One table; any red
 * gate, or a harness that broke, fails the bench. Each harness's temporary directory is the race's
 * own: the harnesses name their stores by gate alone, so two runs sharing one (a lane's beside the
 * race) write into each other's stores.
 */
const scaleRace = async (prefix: string, costs: boolean): Promise<void> => {
  const before = Monitor.others(ours);
  await workspace.cargo(
    "-p",
    "bench-store",
    ...(costs ? [] : ["-p", "bench-driver"]),
    "-p",
    "bench-merge",
    "-p",
    "bench-core",
    ...(costs ? [] : ["-p", "bench-peer"]),
    "--profile",
    "trace",
  );
  // The bench application's pack, which the packer writes beside its functions.
  await deviceArtifacts();
  await workspace.must(workspace.vp, ["build", "--config", "bench/node.config.ts"], {
    cwd: workspace.package,
  });
  const pack = join(workspace.package, "bench/linear/convex/_embedded/contract.pack");
  if (!costs)
    await workspace.must(workspace.vp, ["build", "--config", "bench/walker.config.ts"], {
      cwd: workspace.package,
    });
  const walker = join(workspace.package, "node_modules/.cache/walker-build/walker.mjs");
  await workspace.must(workspace.vp, ["build", "--config", "bench/oracle/oracle.config.ts"], {
    cwd: workspace.package,
  });
  const socket = join(workspace.package, "node_modules/.cache/oracle-build/socket.mjs");
  const stores = mkdtempSync(join(workspace.scratch, "scale-"));
  const temporary = join(stores, "temporary");
  mkdirSync(temporary);
  // The notes demo's pack, compiled as a native build compiles it and signed with the bench's key.
  await workspace.must(workspace.vp, ["run", "build:ts"], { cwd: workspace.package });
  const key = join(stores, "notes.pem");
  writeFileSync(key, signingKey, { mode: 0o600 });
  await workspace.must(
    "node",
    [
      join(workspace.package, "dist/internal/platform.mjs"),
      "pack",
      join(workspace.root, "demos/notes"),
      stores,
      "notes",
      "--convex",
      "convex",
      "--local",
      "local",
    ],
    { env: workspace.environment({ CONVEX_EMBEDDED_SIGNING_KEY_FILE: key }) },
  );
  const notes = join(stores, "notes.pack");
  const [store, driver, merge, core] = ["store", "driver", "merge", "core"].map((domain) =>
    join(workspace.target, `trace/bench-${domain}`),
  );
  const all = [
    ["device scale", store, ["scale", "store", stores]],
    ["store cipher", store, ["scale", "cipher", stores]],
    ["store ingest", store, ["scale", "ingest", stores]],
    ["device fields", driver, ["scale", "fielded", join(stores, "fielded")]],
    ["device field log", driver, ["scale", "fold", join(stores, "fold")]],
    ["device peer fields", driver, ["scale", "peered", join(stores, "peered")]],
    ["device rich feed", driver, ["scale", "rich", stores]],
    ["search scale", store, ["scale", "search", stores]],
    ["index order", store, ["scale", "order", stores]],
    ["kinds scale", merge, ["scale", "engine"]],
    ["chunk laws", merge, ["merge", "chunk", "laws"]],
    ["fold laws", merge, ["merge", "fold", "laws"]],
    ["seal scale", store, ["scale", "seal"]],
    ["lsm scale", store, ["scale", "lsm"]],
    ["outbox scale", store, ["scale", "outbox"]],
    ["driver scale", driver, ["scale", "driver"]],
    ["counter limit", driver, ["scale", "counter", join(stores, "counter")]],
    ["tick scale", core, ["scale", "tick"]],
    ["host scale", core, ["scale", "host"]],
    ["core replay fields", core, ["scale", "fielded"]],
    ["core sealer", core, ["scale", "sealer"]],
    ["core scale", core, ["scale", "device", pack, join(stores, "core")]],
    ["core bounded", core, ["scale", "bounded", pack, join(stores, "bounded")]],
    ["core auth switch", core, ["scale", "auth", pack, join(stores, "auth")]],
    ["core failover", core, ["scale", "failover", join(stores, "failover")]],
    ["core carry", core, ["scale", "carry", pack, join(stores, "carry")]],
    ["core hosted schedule", core, ["scale", "schedule", pack, join(stores, "schedule")]],
    ["core ceiling forwards", core, ["scale", "ceiling", pack, socket, join(stores, "ceiling")]],
    ["core pack signatures", core, ["scale", "sign", pack, join(stores, "sign")]],
    ["core fresh install", core, ["scale", "fresh", pack, join(stores, "fresh")]],
    ["core page keystroke", core, ["scale", "keystrokes", pack, join(stores, "keystrokes")]],
    ["core taken host", core, ["scale", "taken", pack, join(stores, "taken")]],
    ["core rewound undo", core, ["scale", "rolled", pack, join(stores, "rolled")]],
    ["core sliding watch", core, ["scale", "slid", pack, join(stores, "slid")]],
    ["core refused watch", core, ["scale", "masked", pack, join(stores, "masked")]],
    ["core list after delete", core, ["scale", "deleted", pack, join(stores, "deleted")]],
    ["core dormant page", core, ["scale", "dormant", pack, join(stores, "dormant")]],
    ["core withheld revision", core, ["scale", "revised", pack, join(stores, "revised")]],
    ["core sealed pages", core, ["scale", "stand", pack, join(stores, "stand")]],
    ["core identity pause", core, ["scale", "entered", pack, join(stores, "entered")]],
    ["core directory members", core, ["scale", "members", pack, join(stores, "members")]],
    ["core own stand-ins", core, ["scale", "owned", pack, join(stores, "owned")]],
    ["core wrong answers", core, ["scale", "found", pack, join(stores, "found")]],
    ["core unrelated writes", core, ["scale", "watched", pack, join(stores, "watched")]],
    [
      "core nested inserts",
      core,
      ["scale", "papers", pack, socket, "1-7", "200", join(stores, "papers")],
    ],
    [
      "core inserts pull reads",
      core,
      ["scale", "papers", pack, socket, "grow", "4", "200", join(stores, "papers-grow")],
    ],
    ["core mixed pushes", core, ["scale", "mixed", pack, socket, "50", join(stores, "mixed")]],
    ["core rewritten parts", core, ["scale", "parts", pack, socket, join(stores, "parts")]],
    ["core keeps ceilings", core, ["scale", "keeps", pack, socket, join(stores, "keeps")]],
    ["core undercount", core, ["scale", "undercount", pack, socket, join(stores, "undercount")]],
    ["core written ceilings", core, ["scale", "written", pack, socket, join(stores, "written")]],
    ["core roomless call", core, ["scale", "roomless", pack, socket, join(stores, "roomless")]],
    ["core ended replication", core, ["scale", "ended", pack, socket, join(stores, "ended")]],
    ["core closed push", core, ["scale", "closed", pack, socket, join(stores, "closed")]],
    ["core forward overrun", core, ["scale", "overrun", pack, socket, join(stores, "overrun")]],
    ["core first watch", core, ["scale", "first", pack, socket, join(stores, "first")]],
    ["core idle rows", core, ["scale", "idle", pack, socket, join(stores, "idle")]],
    ["core received blocks", core, ["scale", "received", pack, socket, join(stores, "received")]],
    ["core foreign epoch", core, ["scale", "foreign", pack, socket, join(stores, "foreign")]],
    ["core standing reset", core, ["scale", "stood", pack, socket, join(stores, "stood")]],
    ["core unemptied epoch", core, ["scale", "epochs", pack, socket, join(stores, "epochs")]],
    ["core denied writes", core, ["scale", "denied", pack, socket, join(stores, "denied")]],
    [
      "core forwarded resolves",
      core,
      ["scale", "forwarded", pack, socket, join(stores, "forwarded")],
    ],
    ["core refiled splits", core, ["scale", "refiled", pack, socket, join(stores, "refiled")]],
    ["core collected log", core, ["scale", "collected", pack, socket, join(stores, "collected")]],
    ["core parity collect", core, ["scale", "parity", pack, socket, join(stores, "parity")]],
    ["core unread start", core, ["scale", "unread", pack, socket, join(stores, "unread")]],
    ["core urls", core, ["scale", "urls"]],
    ["core lazy list", core, ["scale", "lazy", pack, socket, join(stores, "lazy")]],
    ["core refused idle", core, ["scale", "refused", pack, socket, join(stores, "refused")]],
    [
      "core structured converges",
      core,
      ["scale", "structured", pack, socket, "1,2,3,4,5,6,7,8,9,10", join(stores, "structured")],
    ],
    ["core shared plain", core, ["scale", "shared", pack, socket, "200", join(stores, "shared")]],
    ["core waited return", core, ["scale", "waited", pack, socket, join(stores, "waited")]],
    [
      "core waited spent",
      core,
      ["scale", "waited", pack, socket, join(stores, "waited-spent"), "spent"],
    ],
    [
      "core waited watched",
      core,
      ["scale", "waited", pack, socket, join(stores, "waited-watched"), "watched"],
    ],
    [
      "core waited unlanded",
      core,
      ["scale", "waited", pack, socket, join(stores, "waited-unlanded"), "unlanded"],
    ],
    ["core answered pushes", core, ["scale", "answered", pack, socket, join(stores, "answered")]],
    ["core pushed keystroke", core, ["scale", "pushed", pack, socket, join(stores, "pushed")]],
    ["core spaced keystroke", core, ["scale", "spaced", notes, socket, join(stores, "spaced")]],
    ["core removed held text", core, ["scale", "removed", pack, socket, join(stores, "removed")]],
    ["core seeded", core, ["scale", "seeded", pack, socket, join(stores, "seeded")]],
    ["core settled child", core, ["scale", "child", pack, socket, join(stores, "child")]],
    ["core archived", core, ["scale", "archived", pack, socket, join(stores, "archived")]],
    ["core restored", core, ["scale", "restored", pack, socket, join(stores, "restored")]],
    [
      "core reversed revisions",
      core,
      ["scale", "reversed", pack, socket, join(stores, "reversed")],
    ],
    ["core keys load", core, ["scale", "keysload", pack, join(stores, "keysload")]],
    ["core hosted heavy", core, ["scale", "heavy", pack, socket, join(stores, "heavy")]],
    ["core devtools edit", core, ["scale", "devtools", pack, socket, join(stores, "devtools")]],
    ["core rejected rollback", core, ["scale", "rejected", pack, socket, join(stores, "rejected")]],
    [
      "core revision savepoint",
      core,
      ["scale", "savepoint", pack, socket, join(stores, "savepoint")],
    ],
    ["core resent answers", core, ["scale", "resent", pack, socket, join(stores, "resent")]],
    ["core kinds keystroke", core, ["scale", "keystroke", pack, socket, join(stores, "keystroke")]],
    ["core keeps parented", core, ["scale", "parented", pack, socket, join(stores, "parented")]],
    ["core spread child", core, ["scale", "spread", pack, socket, join(stores, "spread")]],
    ["core split block", core, ["scale", "split", pack, socket, join(stores, "split")]],
    ["core cleared partition", core, ["scale", "cleared", join(stores, "cleared")]],
    ["core held meter", core, ["scale", "held"]],
    ["core inserted meter", core, ["scale", "inserted"]],
    ["walker scale", "node", ["--no-warnings", walker, "scale"]],
    ["walker publish", "node", ["--no-warnings", walker, "publish"]],
    ["walker shells", "node", ["--no-warnings", walker, "shells"]],
    ["walker known", "node", ["--no-warnings", walker, "known"]],
    ["walker joins", "node", ["--no-warnings", walker, "joins"]],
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
    ["walker attached", "node", ["--no-warnings", walker, "attached"]],
    ["walker unheld", "node", ["--no-warnings", walker, "unheld"]],
    ["walker born", "node", ["--no-warnings", walker, "born"]],
    ["walker lifted", "node", ["--no-warnings", walker, "lifted"]],
    ["walker large", "node", ["--no-warnings", walker, "large"]],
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
    ["walker carry", "node", ["--no-warnings", walker, "carry"]],
    ["walker ingress", "node", ["--no-warnings", walker, "ingress"]],
    ["walker cuts", "node", ["--no-warnings", walker, "cuts"]],
    ["walker sown", "node", ["--no-warnings", walker, "sown"]],
    ["walker keyrings", "node", ["--no-warnings", walker, "keyrings"]],
  ] as const;
  const runs: readonly (readonly [string, string, readonly string[]])[] = costs
    ? [
        ...all.filter(([harness]) => COST_ROWS.has(harness)),
        ["outbox scale", store, ["scale", "outbox", "elsewhere"]],
        ["outbox scale", store, ["scale", "outbox", "doubled"]],
      ]
    : all;
  const ran = runs.map(([harness, program, args]) => {
    console.log(`scale: ${harness}`);
    return { harness, ...workspace.outcome(program, args, { TMPDIR: temporary }) };
  });
  const linked = costs
    ? { code: 0, output: "" }
    : workspace.outcome(
        join(workspace.target, "trace/bench-peer"),
        ["link", "all", join(stores, "link")],
        {
          TMPDIR: temporary,
        },
      );
  if (!costs) console.log(`scale: link rows\n${linked.output}`);
  rmSync(stores, { recursive: true, force: true });
  const scale = new Scale(ran);
  writeFileSync(at(prefix, "scale.txt"), scale.table.text);
  console.log(scale.table.text);
  if (scale.listed.length > 0)
    console.log(`listed scale reds (bench/oracle/reds.json):\n${scale.listed.join("\n")}`);
  quiet(before);
  fail("scale gates are red", [
    ...scale.failures,
    ...(linked.code === 0 ? [] : [`bench-peer link all exited ${linked.code}`]),
  ]);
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
    await mergeRace(out("merge"));
    return;
  }
  if (values.race === "scale" || values.race === "costs") {
    await scaleRace(out(values.race), values.race === "costs");
    return;
  }
  if (values.race === "trace") {
    const domain = decodeDomain(values.domain);
    if (domain === undefined)
      throw new Error(
        `--race trace --domain is register, staged, held, outcome or pages, not ${values.domain}`,
      );
    const [seed] = numbers(values.seed ?? "1") ?? [];
    const [n] = numbers(values.n ?? (domain === "held" ? "1000" : "100")) ?? [];
    if (seed === undefined || n === undefined) throw new Error("--seed and --n are one count each");
    await traceRace(out(`trace-${domain}`), domain, seed, n);
    return;
  }
  if (values.race === "oracle") {
    const [seed] = numbers(values.seed ?? "1") ?? [];
    const [n] = numbers(values.n ?? "300") ?? [];
    if (seed === undefined || n === undefined) throw new Error("--seed and --n are one count each");
    const side = values.side ?? "both";
    if (side !== "both" && side !== "deployment" && side !== "device")
      throw new Error(`--side is deployment or device, not ${side}`);
    await workspace.must(workspace.vp, ["build", "--config", "bench/oracle/oracle.config.ts"], {
      cwd: workspace.package,
    });
    const oracle = join(workspace.package, "node_modules/.cache/oracle-build/oracle.mjs");
    if (side !== "device") {
      const code = await workspace.run(
        "node",
        ["--no-warnings", "--enable-source-maps", oracle, String(n), String(seed), "all"],
        { cwd: workspace.package },
      );
      if (code !== 0) process.exitCode = code;
    }
    if (side !== "deployment") {
      await workspace.must("lake", ["build", "oracle"], { cwd: join(workspace.root, "lean") });
      await workspace.cargo("-p", "bench-store", "--profile", "trace");
      const harness = join(workspace.target, "trace/bench-store");
      const code = await workspace.run(harness, ["twin", String(n), String(seed), "all"], {
        cwd: workspace.root,
      });
      if (code !== 0) process.exitCode = code;
      // The room order's two ports (bench/oracle/rooms.ts) over the same seeds.
      const parity = `${out("oracle")}.rooms.jsonl`;
      await workspace.must(harness, ["twin", "rooms", "parity", parity, String(seed), String(n)], {
        cwd: workspace.root,
      });
      const parted = await workspace.run("node", ["--no-warnings", oracle, "rooms", parity], {
        cwd: workspace.package,
      });
      if (parted !== 0) process.exitCode = parted;
      // One room's streams as bytes between real device keys and a real store
      // (`bench/peer/src/rooms.rs`), and its overlay's degree, heads and routes (`fingers.rs`).
      await workspace.cargo("-p", "bench-peer", "--profile", "trace");
      const peer = join(workspace.target, "trace/bench-peer");
      for (const args of [
        ["rooms", "all", mkdtempSync(join(workspace.scratch, "rooms-"))],
        ["fingers"],
      ]) {
        const code = await workspace.run(peer, args, { cwd: workspace.root });
        if (code !== 0) process.exitCode = code;
      }
      // Two principals' real cores sharing a room over the deployment's own code in process
      // (`bench/core/src/scale/paired.rs`): the bench application's pack and the socket.
      await deviceArtifacts();
      // The build stamps the signed pack's key into the generated contract, which
      // `tools/generate.ts` writes without one: the tree is left as generate leaves it.
      const contract = join(workspace.package, "bench/linear/convex/_embedded/contract.ts");
      const generated = readFileSync(contract, "utf8");
      await workspace.must(workspace.vp, ["build", "--config", "bench/node.config.ts"], {
        cwd: workspace.package,
      });
      writeFileSync(contract, generated);
      await workspace.cargo("-p", "bench-core", "--profile", "trace");
      const paired = await workspace.run(
        join(workspace.target, "trace/bench-core"),
        [
          "scale",
          "paired",
          join(workspace.package, "bench/linear/convex/_embedded/contract.pack"),
          join(workspace.package, "node_modules/.cache/oracle-build/socket.mjs"),
          mkdtempSync(join(workspace.scratch, "paired-")),
        ],
        { cwd: workspace.package },
      );
      if (paired !== 0) process.exitCode = paired;
      // A join's results through the device's decode and rebuild (`bench/core/src/scale/joins.rs`).
      const joins = await workspace.run(
        join(workspace.target, "trace/bench-core"),
        [
          "scale",
          "joins",
          join(workspace.package, "bench/linear/convex/_embedded/contract.pack"),
          join(workspace.package, "node_modules/.cache/oracle-build/socket.mjs"),
          mkdtempSync(join(workspace.scratch, "joins-")),
        ],
        { cwd: workspace.package },
      );
      if (joins !== 0) process.exitCode = joins;
      // The sealer's rooms (`bench/core/src/scale/sealer.rs`): an honest member, a phished
      // invite, a forwarded one, a forged log, a stolen device's add and an offline removal.
      const sealed = await workspace.run(join(workspace.target, "trace/bench-core"), [
        "scale",
        "rooms",
      ]);
      if (sealed !== 0) process.exitCode = sealed;
    }
    return;
  }
  if (values.race === "slot") {
    await slotRace(out("slot"));
    return;
  }
  if (values.race === "nearby") {
    await workspace.build("native");
    await workspace.cargo("-p", "bench-peer", "--profile", "trace");
    await workspace.build("wasm");
    await workspace.build("wasm", "--heap");
    for (const config of ["bench/nearby.config.ts", "bench/relayed.config.ts"])
      await workspace.must(workspace.vp, ["build", "--config", config], { cwd: workspace.package });
    const passed = await new NearbyCheck(
      join(workspace.target, "trace/bench-peer"),
      join(workspace.package, "node_modules/.cache/nearby-node-build/nearby.mjs"),
      join(workspace.package, "../platforms", addonTarget(), "convex-embedded.node"),
      join(workspace.package, "node_modules/.cache/relayed-build"),
      join(workspace.package, "dist/wasm"),
      join(workspace.target, "heap/wasm"),
    ).run();
    if (!passed) process.exitCode = 1;
    return;
  }
  if (values.race !== "product")
    throw new Error(
      `--race is merge, scale, costs, trace, oracle, nearby, slot or product, not ${values.race}`,
    );
  if (values.host === "node" || values.host === "bun") {
    if (values.venue === "backend") {
      await backendRace(values.host, out("product"), numbers(values.scales) ?? [200], undefined);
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
      await backendRace(values.host, out("product"), numbers(values.scales) ?? [200], undefined, [
        ours,
        plain,
      ]);
    } else {
      throw new Error(`--venue is backend or cloud; not ${values.venue}`);
    }
    return;
  }
  if (values.host !== "browser")
    throw new Error(`--host is browser, node or bun, not ${values.host}`);
  if (values.venue === "backend") {
    await backendRace(
      "node",
      out("product"),
      numbers(values.scales) ?? [200],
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
      out("product"),
      numbers(values.scales) ?? [200],
      list(values.browsers) ?? ["chromium", "webkit"],
      [ours, undefined],
    );
    return;
  }
  throw new Error(`--venue is backend or cloud, not ${values.venue}`);
};

try {
  await main();
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exitCode = 1;
}
