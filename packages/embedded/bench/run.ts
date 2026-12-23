/**
 * The bench's one command (`node packages/embedded/bench/run.ts --help`): the seeded whole-system
 * oracle and the deterministic gates. SPEC.md specifies them; each report lands under
 * `target/bench`.
 */
import { spawnSync } from "node:child_process";
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, relative, resolve } from "node:path";
import { parseArgs } from "node:util";

import { signingKey } from "./benchkey.ts";
import { CarriedCheck } from "./runner/carried.ts";
import { Folds } from "./runner/merge.ts";
import { NearbyCheck } from "./runner/nearby.ts";
import { StagedCheck } from "./runner/staged.ts";
import { TypistsCheck } from "./runner/typists.ts";
import { Oracle, type Port } from "./runner/oracle.ts";
import { type Ran, Scale } from "./runner/scale.ts";
import { Workspace } from "./runner/workspace.ts";

const HELP = `node packages/embedded/bench/run.ts --race oracle|gates [options]   (lists are comma-separated)

  --race oracle             the growth sweep on the deployment (bench/oracle) and on the device
                            (bench-store twin growth), the device's tail gate (twin tails), its
                            vector search held to the reference (twin vectors), and
                            --n histories from --seed of the notes demo's room world drawn on two
                            members' real cores (bench-core scale oracle)
  --race gates              the gates only a count, a byte or a second port can fail, one table
                            failing on any red: the rows of --rows
  --rows R,...              with --race gates; default parity,store,crypto,costs,peer
                              parity      the merge engine's fold and chunk laws and its two
                                          ports' parity, and the keyed register against its Lean
                                          oracle
                              store       the LSM, the memtable, the outbox, the cipher, the index
                                          order and search
                              crypto      sealing, the sealer's layouts, ops and attacks, and
                                          pack signatures
                              costs       the core's and the driver's cost, memory and limit rows
                              fast        the cheap cost rows of those alone
                              peer        the relay's buffer, hostile bytes and socket, and a
                                          room's overlay
                              host        a panic on the host loop's pass on --host node or bun
                                          (bench/panicked.ts), and the device key's secret slot
                                          in each browser's store worker (bench/slot)
                              nearby      a Chromium and a WebKit device linking by key through a
                                          local relay and a gated relay (bench/runner/nearby.ts)
                              browser     two Chromium devices and a WebKit device typing into one
                                          note on a private local backend, through going offline,
                                          a backend restart and the leader tab closed and crashed
                                          (bench/runner/typists.ts)
                              staged      a Chromium device's sealed call waiting for its keys, its
                                          worker killed and its account signed out: what the page
                                          leaves in localStorage (bench/runner/staged.ts)
                              carried     a signed-in Chromium page's staged call, its worker killed
                                          and its browser closed, run once by its own account's next
                                          page and by no other's (bench/runner/carried.ts)
                              slow        the fold's gate at 2000 steps and the LSM's scale rows, which
                                          take over 40 CPU-minutes and 8 minutes: the integrator's
                                          scale gates run them once on main
                              enterprise  the notes demo at enterprise scale on a private local
                                          backend, each size axis at N and at 10N (bench/scale.ts)
  --side deployment|device  with --race oracle: one side alone (default both)
  --n N                     with --race oracle the histories (default 300)
  --seed N                  with --race oracle the first history's (default 1)
  --host node|bun           with --rows host: the panicked row's runtime (default node)
  --browsers B,...          with --rows host or nearby: chromium, webkit (default both)
  --axes A,...              with --rows enterprise: pages, blocks, history, spaces, devices, web
  --out PREFIX              report prefix (default target/bench/<race>)`;

const GROUPS = [
  "parity",
  "store",
  "crypto",
  "costs",
  "fast",
  "peer",
  "host",
  "nearby",
  "staged",
  "carried",
  "browser",
  "enterprise",
  "slow",
] as const;
type Group = (typeof GROUPS)[number];
const DEFAULT: readonly Group[] = ["parity", "store", "crypto", "costs", "peer"];

/** The cost rows `--rows fast` keeps: the cheap ones, which a change to a hot path reruns. */
const FAST: ReadonlySet<string> = new Set([
  "core answered pushes",
  "core plain answers",
  "core pushed keystroke",
  "core query set",
  "core spaced keystroke",
  "core page keystroke",
  "core bounded",
  "chunk laws",
  "outbox elsewhere",
  "outbox doubled",
]);

/** The rows that report sizes and hold no gate, judged by their exit alone. */
const REPORTS: ReadonlySet<string> = new Set(["lsm tails", "memtable scale"]);

const workspace = new Workspace();

const { values } = parseArgs({
  options: {
    race: { type: "string" },
    rows: { type: "string" },
    host: { type: "string", default: "node" },
    axes: { type: "string" },
    seed: { type: "string" },
    side: { type: "string" },
    n: { type: "string" },
    browsers: { type: "string" },
    out: { type: "string" },
    help: { type: "boolean", short: "h" },
  },
});

const list = (value: string | undefined): string[] | undefined =>
  value === undefined ? undefined : value.split(",").filter(Boolean);

const count = (value: string | undefined, fallback: string, name: string): number => {
  const parsed = Number(value ?? fallback);
  if (!Number.isInteger(parsed) || parsed < 1) throw new Error(`${name} is a positive count`);
  return parsed;
};

const at = (prefix: string, suffix: string): string =>
  join(dirname(prefix), `${basename(prefix)}.${suffix}`);

const fail = (what: string, failures: readonly string[]): void => {
  if (failures.length > 0) throw new Error(`${what}:\n${failures.join("\n")}`);
};

const built = (name: string): string => join(workspace.target, `trace/${name}`);
const cached = (path: string): string => join(workspace.package, "node_modules/.cache", path);

/** The pack compiler and ICU data the application builds and every device they open need. */
const deviceArtifacts = async (): Promise<void> => {
  await workspace.build("packer");
  await workspace.build("icu");
};

/** The bench application's pack and the Node build that loads it, whose build stamps the signed
 * pack's key into the generated contract, which `tools/generate.ts` writes without one: the tree
 * is left as generate leaves it. */
const linearPack = async (): Promise<string> => {
  await workspace.must(workspace.vp, ["pack"], { cwd: workspace.package });
  await deviceArtifacts();
  const contract = join(workspace.package, "bench/linear/convex/_embedded/contract.ts");
  const generated = readFileSync(contract, "utf8");
  await workspace.must(workspace.vp, ["build", "--config", "bench/node.config.ts"], {
    cwd: workspace.package,
  });
  writeFileSync(contract, generated);
  return join(workspace.package, "bench/linear/convex/_embedded/contract.pack");
};

/** The notes demo's pack in `stores`, compiled as a native build compiles it and signed with the
 * bench's key. */
const notesPack = async (stores: string): Promise<string> => {
  await workspace.must(workspace.vp, ["run", "build:ts"], { cwd: workspace.package });
  await deviceArtifacts();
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
  return join(stores, "notes.pack");
};

/** The deployment's modules the oracle and the core's gates run in process: its sweep, its
 * socket and its reserved parts. */
const oracleBuild = async (): Promise<{ sweep: string; socket: string }> => {
  await workspace.must(workspace.vp, ["build", "--config", "bench/oracle/oracle.config.ts"], {
    cwd: workspace.package,
  });
  return {
    sweep: cached("oracle-build/sweep.mjs"),
    socket: cached("oracle-build/socket.mjs"),
  };
};

/** The build's command line as the package ships it. */
const platformBuild = async (): Promise<string> => {
  await workspace.must(workspace.vp, ["run", "build:ts"], { cwd: workspace.package });
  await deviceArtifacts();
  return join(workspace.package, "dist/internal/platform.mjs");
};

const walkerBuild = async (): Promise<string> => {
  await workspace.must(workspace.vp, ["build", "--config", "bench/walker.config.ts"], {
    cwd: workspace.package,
  });
  return cached("walker-build/walker.mjs");
};

/**
 * The whole-field oracle: the deployment's growth sweep (the quadratic gate on the deployment's
 * own code, bench/oracle/growth.ts), the device's real held state over --n histories from --seed
 * with its growth sweep and tail gate (bench-store twin), and the notes demo's room world on two
 * members' real cores (bench-core scale oracle). Each process's exit code is its verdict.
 */
const oracleRace = async (prefix: string): Promise<void> => {
  const n = count(values.n, "300", "--n");
  const seed = count(values.seed, "1", "--seed");
  const side = values.side ?? "both";
  if (side !== "both" && side !== "deployment" && side !== "device")
    throw new Error(`--side is deployment or device, not ${side}`);
  const failed: string[] = [];
  const judge = (name: string, code: number): void => {
    if (code === 0) return;
    failed.push(`${name} (exit ${code})`);
    process.exitCode = code;
  };
  const { sweep, socket } = await oracleBuild();
  if (side !== "device") {
    judge(
      "deployment growth",
      await workspace.run("node", ["--no-warnings", "--enable-source-maps", sweep], {
        cwd: workspace.package,
      }),
    );
  }
  if (side !== "deployment") {
    await workspace.cargo("-p", "bench-store", "-p", "bench-core", "--profile", "trace");
    for (const arm of ["growth", "tails", "copies", "vectors", "retired"])
      judge(
        `twin ${arm}`,
        await workspace.run(built("bench-store"), ["twin", arm], { cwd: workspace.root }),
      );
    const rooms = mkdtempSync(join(workspace.scratch, "room-world-"));
    try {
      judge(
        "room world",
        await workspace.run(
          built("bench-core"),
          [
            "scale",
            "oracle",
            await notesPack(rooms),
            socket,
            join(rooms, "world"),
            String(n),
            String(seed),
          ],
          { cwd: workspace.package },
        ),
      );
    } finally {
      rmSync(rooms, { recursive: true, force: true });
    }
  }
  const verdict = failed.length === 0 ? "every process exited 0" : `FAILED ${failed.join(", ")}`;
  const line = `oracle race: ${verdict}\n`;
  writeFileSync(at(prefix, "txt"), line);
  process.stdout.write(line);
};

/**
 * Hold the order-independent fold to its laws and its two ports to one output: typing at a
 * text's and a list's end and front costs one log factor at `n` and `10n`, and every line of each
 * trace both ports replay must match. The fold's own gate is the `slow` row.
 */
const foldParity = async (runner: string, prefix: string, say: string[]): Promise<string[]> => {
  const harness = built("bench-merge");
  const folder = join(workspace.scratch, "folds");
  mkdirSync(folder, { recursive: true });
  const traced = (...rest: string[]) => workspace.job(harness, ["merge", "fold", ...rest]);
  const typing = traced("typing", "2000");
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
  const cycles = join(folder, "fold-cycles.json");
  const floored = join(folder, "fold-seeded.json");
  const reopened = join(folder, "fold-reopened.json");
  const written = await Promise.all([
    ...generated.map((each) => each.job),
    traced("trace", "3", "600", "3", cycles, "cycles"),
    traced("trace", "3", "1200", "3", floored, "seeded"),
    traced("trace", "5", "1200", "3", reopened, "reopened"),
  ]);
  const red: string[] = [];
  for (const [place, ran] of written.entries())
    if (ran.code !== 0) red.push(`a fold trace (${place}) exited ${ran.code}`);
  const done = await typing;
  writeFileSync(at(prefix, "fold-typing.jsonl"), done.output);
  say.push(done.output.trim());
  if (done.code !== 0) red.push(`fold-typing exited ${done.code}`);
  const paths = [...generated.map((each) => each.path), cycles, floored, reopened];
  const [rust, typescript] = await Promise.all([
    workspace.job(harness, ["merge", "fold", "replay", ...paths]),
    workspace.job("node", [runner, "fold", "replay", ...paths]),
  ]);
  writeFileSync(at(prefix, "fold.txt"), rust.output);
  const folds = new Folds(rust.output, typescript.output);
  say.push(folds.table().text);
  return [...red, ...folds.failures];
};

/**
 * The chunk core's gates and its two ports' parity (`bench/merge/src/merge/chunk.rs`,
 * `bench/walker/chunk.ts`): the adversarial search, the marks search, the hostile span, a mark's
 * documents a check, typing's and the containers' documents a check and a fold, the lists search,
 * the trees' and the keyed values' searches and documents an op, every kind's render and diff
 * through its field's containers, then the searches, the hostile span, the codec's fixtures and
 * the lists, trees, keyed and kinds searches in both ports, line for line, and the keyed register
 * of the Lean oracle (`lean/Oracle/Register.lean`) against both. Answers each red gate and each
 * line the ports part on.
 */
const chunkParity = async (runner: string, prefix: string, say: string[]): Promise<string[]> => {
  const harness = built("bench-merge");
  const red: string[] = [];
  const gates = [
    ["search", "500"],
    ["marks", "500"],
    ["hostile"],
    ["ahead"],
    ["markcost"],
    ["keystrokes"],
    ["containers"],
    ["lists", "500"],
    ["listcost"],
    ["trees", "300"],
    ["treecost"],
    ["keyed", "300"],
    ["keyedcost"],
    ["keyedhostile"],
    ["kinds", "100"],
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
  const ports: Port[] = [
    { name: "rust", program: harness, args: ["merge", "chunk", "oracle"] },
    { name: "typescript", program: "node", args: [runner, "chunk", "oracle"] },
  ];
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

/**
 * The Rust gate folds every causal order alike, filters to exactly a frontier's fold and refuses
 * exactly the closure of its roots at `n` and `10n` with 2, 3 and 10 writers.
 */
const foldGate = async (prefix: string): Promise<string[]> => {
  await workspace.cargo("-p", "bench-merge", "--profile", "trace");
  const gate = await workspace.job(built("bench-merge"), [
    "merge",
    "fold",
    "gate",
    "2000",
    "2",
    "3",
    "10",
  ]);
  writeFileSync(at(prefix, "fold-gate.jsonl"), gate.output);
  console.log(gate.output.trim());
  return gate.code === 0 ? [] : [`fold-gate exited ${gate.code}`];
};

/**
 * A record's outcome in the Lean oracle (`lean/Oracle/Outcome.lean`) against its two ports, on
 * drawn traces of 100 and 1,000 records: the deployment's step (`bench/walker/outcome.ts`) at
 * every event, the device's (`bench/driver/src/outcome.rs`) at every event it meets from a state
 * it holds. Answers each line a port parts on.
 */
const outcomeParity = async (runner: string, prefix: string): Promise<string[]> => {
  await workspace.cargo("-p", "bench-driver", "--profile", "trace");
  const oracle = new Oracle(workspace, "outcome");
  const ports: Port[] = [
    { name: "rust", program: built("bench-driver"), args: ["outcome", oracle.binary()] },
    { name: "typescript", program: "node", args: [runner, "outcome"] },
  ];
  return [100, 1000].flatMap((n) => {
    const drawn = at(prefix, `outcome-drawn-source-${n}.json`);
    oracle.draw(1, n, drawn);
    return oracle
      .compare(`drawn ${n}`, drawn, at(prefix, `outcome-drawn-${n}.json`), ports, true)
      .flatMap((parity) => parity.red);
  });
};

/** The fold and chunk parity between the Rust and TypeScript ports, over the engine's laws, and
 * the outcome's ports against its Lean oracle. */
const parityRace = async (prefix: string): Promise<string[]> => {
  await workspace.cargo("-p", "bench-merge", "--profile", "trace");
  const runner = await walkerBuild();
  const [folded, chunked] = [[] as string[], [] as string[]];
  const [fold, chunk, outcome] = await Promise.all([
    foldParity(runner, prefix, folded),
    chunkParity(runner, prefix, chunked),
    outcomeParity(runner, prefix),
  ]);
  for (const line of [...folded, ...chunked]) console.log(line);
  return [...fold, ...chunk, ...outcome];
};

/** One row of the gates' table: a harness, the program that runs it and its arguments. */
type Row = readonly [name: string, program: string, args: readonly string[], group: Group];

/** What the rows' arguments name: the stores' directory, the bench application's pack and the
 * notes demo's, the deployment's socket, the TypeScript port and the build's command line. */
interface Venue {
  readonly stores: string;
  readonly pack: string;
  readonly notes: string;
  readonly socket: string;
  readonly walker: string;
  readonly platform: string;
}

const PLACED: Venue = {
  stores: "<stores>",
  pack: "<pack>",
  notes: "<notes>",
  socket: "<socket>",
  walker: "<walker>",
  platform: "<platform>",
};

const rowsOf = (venue: Venue): readonly Row[] => {
  const { stores, pack, notes, socket, walker, platform } = venue;
  const [store, driver, merge, core] = [
    built("bench-store"),
    built("bench-driver"),
    built("bench-merge"),
    built("bench-core"),
  ];
  const dir = (name: string): string => join(stores, name);
  return [
    ["kinds scale", merge, ["scale", "engine"], "parity"],
    ["chunk laws", merge, ["merge", "chunk", "laws"], "parity"],
    ["fold laws", merge, ["merge", "fold", "laws"], "parity"],
    ["store cipher", store, ["scale", "cipher", stores], "store"],
    ["search scale", store, ["scale", "search", stores], "store"],
    ["vector scale", store, ["scale", "vector", stores], "store"],
    ["index order", store, ["scale", "order", stores], "store"],
    ["idle reopen", store, ["scale", "idle", stores], "store"],
    ["lsm scale", store, ["scale", "lsm"], "slow"],
    ["lsm tails", store, ["scale", "tails"], "store"],
    ["memtable scale", store, ["scale", "memtable"], "store"],
    ["held lent ranks", store, ["twin", "lent"], "store"],
    ["outbox scale", store, ["scale", "outbox"], "store"],
    ["asks forgotten", store, ["scale", "asks"], "store"],
    ["archived removed", store, ["scale", "archived"], "store"],
    ["counted pairs", store, ["scale", "counted"], "store"],
    ["dropped uploads", store, ["scale", "dropped"], "store"],
    ["late rows", store, ["scale", "late"], "store"],
    ["withdrawn units", store, ["scale", "withdrawn"], "store"],
    ["outbox elsewhere", store, ["scale", "outbox", "elsewhere"], "store"],
    ["outbox doubled", store, ["scale", "outbox", "doubled"], "store"],
    ["outbox downgraded", store, ["scale", "outbox", "downgraded"], "store"],
    ["seal scale", store, ["scale", "seal"], "crypto"],
    ["core sealer", core, ["scale", "sealer"], "crypto"],
    ["core pack signatures", core, ["scale", "sign", pack, dir("sign")], "crypto"],
    ["core second pack", core, ["scale", "repacked", pack, dir("repacked")], "store"],
    ["core frozen layouts", core, ["scale", "layouts", dir("layouts.jsonl")], "crypto"],
    [
      "walker layouts",
      "node",
      ["--no-warnings", walker, "layouts", dir("layouts.jsonl")],
      "crypto",
    ],
    ["driver gates", driver, ["scale", "driver"], "costs"],
    ["driver edge", driver, ["scale", "edge"], "costs"],
    ["driver resident", driver, ["scale", "resident"], "costs"],
    ["counter limit", driver, ["scale", "counter", dir("counter")], "costs"],
    ["driver tails", driver, ["scale", "tails", dir("tails")], "costs"],
    ["driver read rows", driver, ["scale", "read", dir("read")], "costs"],
    ["driver written rows", driver, ["scale", "written", dir("written")], "costs"],
    ["tick scale", core, ["scale", "tick"], "costs"],
    ["host scale", core, ["scale", "host"], "costs"],
    ["core rejoins", core, ["scale", "rejoins"], "costs"],
    [
      "core page keystroke",
      core,
      ["scale", "keystrokes", pack, socket, dir("keystrokes")],
      "costs",
    ],
    ["core bounded", core, ["scale", "bounded", pack, dir("bounded")], "costs"],
    ["core inserts", core, ["scale", "inserts", pack, dir("inserts")], "costs"],
    ["core auth switch", core, ["scale", "auth", pack, dir("auth")], "costs"],
    ["core memory limit", core, ["scale", "exhausted", pack, dir("exhausted")], "costs"],
    ["core sized record", core, ["scale", "sized", pack, socket, dir("sized")], "costs"],
    ["core foreseen pushes", core, ["scale", "foreseen", pack, socket, dir("foreseen")], "costs"],
    ["core handed ranges", core, ["scale", "handed", pack, socket, dir("handed")], "costs"],
    ["core spaced keystroke", core, ["scale", "spaced", notes, socket, dir("spaced")], "costs"],
    ["core two writers", core, ["scale", "spaced", "two", notes, socket, dir("two")], "costs"],
    [
      "core forwarded holder",
      core,
      ["scale", "spaced", "holder", pack, socket, dir("holder")],
      "costs",
    ],
    [
      "core projection writer",
      core,
      ["scale", "spaced", "projection", pack, socket, dir("projection")],
      "costs",
    ],
    [
      "core reopened writer",
      core,
      ["scale", "spaced", "reopened", pack, socket, dir("reopened")],
      "costs",
    ],
    [
      "core reopened offline writer",
      core,
      ["scale", "spaced", "reoffline", pack, socket, dir("reoffline")],
      "costs",
    ],
    [
      "core reopened alone writer",
      core,
      ["scale", "spaced", "alone", pack, socket, dir("alone")],
      "costs",
    ],
    [
      "core reopened own writer",
      core,
      ["scale", "spaced", "own", pack, socket, dir("own")],
      "costs",
    ],
    [
      "core reopened mixed writer",
      core,
      ["scale", "spaced", "mixed", pack, socket, dir("mixed")],
      "costs",
    ],
    [
      "core reopened parked writer",
      core,
      ["scale", "spaced", "parked", pack, socket, dir("parked")],
      "costs",
    ],
    ["core begun writer", core, ["scale", "spaced", "begun", pack, socket, dir("begun")], "costs"],
    [
      "core cleared reader",
      core,
      ["scale", "spaced", "cleared", pack, socket, dir("cleared")],
      "costs",
    ],
    [
      "core passed caller",
      core,
      ["scale", "spaced", "passed", pack, socket, dir("passed")],
      "costs",
    ],
    [
      "core cleared author",
      core,
      ["scale", "spaced", "removed", pack, socket, dir("removed")],
      "costs",
    ],
    ["core idle reader", core, ["scale", "spaced", "idle", pack, socket, dir("idle")], "costs"],
    [
      "core lagging tab",
      core,
      ["scale", "spaced", "lagging", pack, socket, dir("lagging")],
      "costs",
    ],
    ["core suspended tab", core, ["scale", "spaced", "away", pack, socket, dir("away")], "costs"],
    ["core raced writer", core, ["scale", "spaced", "raced", pack, socket, dir("raced")], "costs"],
    [
      "core respanned writer",
      core,
      ["scale", "spaced", "respanned", pack, socket, dir("respanned")],
      "costs",
    ],
    ["core pinned row", core, ["scale", "spaced", "pinned", pack, socket, dir("pinned")], "costs"],
    [
      "core waiting writer",
      core,
      ["scale", "spaced", "behind", pack, socket, dir("behind")],
      "costs",
    ],
    [
      "core emptied writer",
      core,
      ["scale", "spaced", "emptied", pack, socket, dir("emptied")],
      "costs",
    ],
    [
      "core reopened newer writer",
      core,
      ["scale", "spaced", "newer", pack, socket, dir("newer")],
      "costs",
    ],
    ["core older landing", core, ["scale", "spaced", "older", pack, socket, dir("older")], "costs"],
    [
      "core stayed writer",
      core,
      ["scale", "spaced", "stayed", pack, socket, dir("stayed")],
      "costs",
    ],
    [
      "core seeded writer",
      core,
      ["scale", "spaced", "seeded", pack, socket, dir("seeded")],
      "costs",
    ],
    [
      "core outside writer",
      core,
      ["scale", "spaced", "outside", pack, socket, dir("outside")],
      "costs",
    ],
    [
      "core unshown writer",
      core,
      ["scale", "spaced", "unshown", pack, socket, dir("unshown")],
      "costs",
    ],
    [
      "core unanchored writer",
      core,
      ["scale", "spaced", "unanchored", pack, socket, dir("unanchored")],
      "costs",
    ],
    [
      "core continued page",
      core,
      ["scale", "spaced", "continued", pack, socket, dir("continued")],
      "costs",
    ],
    [
      "core relaunched writer",
      core,
      ["scale", "spaced", "relaunched", pack, socket, dir("relaunched")],
      "costs",
    ],
    [
      "core unwritten keystroke",
      core,
      ["scale", "spaced", "unwritten", pack, socket, dir("unwritten")],
      "costs",
    ],
    [
      "core frozen keystroke",
      core,
      ["scale", "spaced", "frozen", pack, socket, dir("frozen")],
      "costs",
    ],
    [
      "core corrected keystroke",
      core,
      ["scale", "spaced", "corrected", pack, socket, dir("corrected")],
      "costs",
    ],
    [
      "core unwatched keystroke",
      core,
      ["scale", "spaced", "unwatched", pack, socket, dir("unwatched")],
      "costs",
    ],
    [
      "core departed writer",
      core,
      ["scale", "spaced", "departed", pack, socket, dir("departed")],
      "costs",
    ],
    [
      "core excluded keystroke",
      core,
      ["scale", "spaced", "excluded", pack, socket, dir("excluded")],
      "costs",
    ],
    [
      "core lone keystrokes",
      core,
      ["scale", "spaced", "issued", pack, socket, dir("issued")],
      "costs",
    ],
    [
      "core together keystrokes",
      core,
      ["scale", "spaced", "together", pack, socket, dir("together")],
      "costs",
    ],
    [
      "core unnamed follows",
      core,
      ["scale", "spaced", "unnamed", pack, socket, dir("unnamed")],
      "costs",
    ],
    [
      "core obliged writes",
      core,
      ["scale", "spaced", "obliged", pack, socket, dir("obliged")],
      "costs",
    ],
    [
      "core stale backlog",
      core,
      ["scale", "spaced", "backlog", pack, socket, dir("backlog")],
      "costs",
    ],
    [
      "core blamed close",
      core,
      ["scale", "spaced", "blamed", pack, socket, dir("blamed")],
      "costs",
    ],
    ["core split push", core, ["scale", "spaced", "split", pack, socket, dir("split")], "costs"],
    [
      "core undeleted row",
      core,
      ["scale", "spaced", "undeleted", notes, socket, dir("undeleted")],
      "costs",
    ],
    [
      "core waited writer",
      core,
      ["scale", "spaced", "waited", notes, socket, dir("waited")],
      "costs",
    ],
    [
      "core unseen writer",
      core,
      ["scale", "spaced", "unseen", pack, socket, dir("unseen")],
      "costs",
    ],
    [
      "core dismissed member",
      core,
      ["scale", "spaced", "dismissed", notes, socket, dir("dismissed")],
      "costs",
    ],
    [
      "core observed reports",
      core,
      ["scale", "spaced", "observed", notes, socket, dir("observed")],
      "costs",
    ],
    [
      "core refused writer",
      core,
      ["scale", "spaced", "refused", pack, socket, dir("refused")],
      "costs",
    ],
    [
      "core projected watches",
      core,
      ["scale", "spaced", "projections", pack, socket, dir("projections")],
      "costs",
    ],
    [
      "core applied notices",
      core,
      ["scale", "spaced", "noticed", notes, socket, dir("noticed")],
      "costs",
    ],
    [
      "core barred refusals",
      core,
      ["scale", "spaced", "barred", notes, socket, dir("barred")],
      "costs",
    ],
    ["core rooms down", core, ["scale", "downed", notes, socket, dir("downed")], "costs"],
    ["core reserved reads", core, ["scale", "reserved", notes, socket, dir("reserved")], "costs"],
    ["core known prints", core, ["scale", "known", notes, pack, socket, dir("known")], "costs"],
    ["core kept frames", core, ["scale", "kept", notes, socket, dir("kept")], "costs"],
    ["core unopened titles", core, ["scale", "unopened", notes, socket, dir("unopened")], "costs"],
    [
      "oracle reserved parts",
      "node",
      ["--no-warnings", cached("oracle-build/reserved.mjs")],
      "costs",
    ],
    ["oracle signer era", "node", ["--no-warnings", cached("oracle-build/signers.mjs")], "costs"],
    ["oracle keyring reap", "node", ["--no-warnings", cached("oracle-build/reaped.mjs")], "costs"],
    [
      "demo title edits",
      "node",
      ["--no-warnings", join(workspace.root, "demos/notes/lib/title.check.ts")],
      "costs",
    ],
    [
      "oracle sealed uploads",
      "node",
      ["--no-warnings", cached("oracle-build/filings.mjs")],
      "costs",
    ],
    [
      "oracle declared literals",
      "node",
      ["--no-warnings", cached("oracle-build/declared.mjs")],
      "costs",
    ],
    [
      "declared literals",
      "node",
      ["--no-warnings", join(workspace.package, "bench/declared.ts"), platform],
      "costs",
    ],
    ["core created page", core, ["scale", "created", notes, socket, dir("created")], "costs"],
    ["core own writes", core, ["scale", "owned", notes, socket, dir("owned")], "costs"],
    ["core followed rows", core, ["scale", "followed", notes, socket, dir("followed")], "costs"],
    ["core renamed session", core, ["scale", "renamed", notes, socket, dir("renamed")], "costs"],
    ["core scrolled list", core, ["scale", "scrolled", notes, socket, dir("scrolled")], "costs"],
    ["core resident rows", core, ["scale", "resident", notes, socket, dir("resident")], "costs"],
    ["core grown list", core, ["scale", "grown", notes, pack, socket, dir("grown")], "costs"],
    ["core outboxed writes", core, ["scale", "outboxed", notes, socket, dir("outboxed")], "costs"],
    ["core parked action", core, ["scale", "parked", pack, socket, dir("parked")], "costs"],
    ["core undone run", core, ["scale", "undone", pack, socket, dir("undone")], "costs"],
    ["core belated forward", core, ["scale", "belated", pack, socket, dir("belated")], "costs"],
    [
      "core forged refusal",
      core,
      ["scale", "mismatched", pack, socket, dir("mismatched")],
      "costs",
    ],
    ["core text naming a row", core, ["scale", "naming", pack, socket, dir("naming")], "costs"],
    ["core unmade insert", core, ["scale", "unmade", pack, socket, dir("unmade")], "costs"],
    ["core founded", core, ["scale", "founded", notes, pack, socket, dir("founded")], "costs"],
    ["core receipt replays", core, ["scale", "rejoined", pack, socket, dir("rejoined")], "costs"],
    ["core unfiled insert", core, ["scale", "unfiled", pack, socket, dir("unfiled")], "costs"],
    ["core laid arguments", core, ["scale", "laid", pack, socket, dir("laid")], "costs"],
    ["core quoted argument", core, ["scale", "quoted", pack, socket, dir("quoted")], "costs"],
    ["core resealed forward", core, ["scale", "resealed", pack, socket, dir("resealed")], "costs"],
    ["core plain answers", core, ["scale", "answers", pack, socket, dir("answers")], "costs"],
    ["core withheld rows", core, ["scale", "withheld", pack, socket, dir("withheld")], "crypto"],
    ["core revised growth", core, ["scale", "revised", pack, dir("revised")], "crypto"],
    ["core partition left", core, ["scale", "left", pack, socket, dir("left")], "costs"],
    ["core stored file", core, ["scale", "stored", pack, socket, dir("stored")], "costs"],
    ["core terminal ended", core, ["scale", "terminal", pack, socket, dir("terminal")], "costs"],
    ["core removed fields", core, ["scale", "removed", pack, socket, dir("removed")], "costs"],
    ["core lost answer", core, ["scale", "lost", pack, socket, dir("lost")], "costs"],
    ["core first key", core, ["scale", "keyed", pack, socket, dir("keyed")], "costs"],
    ["core close forwarded", core, ["scale", "closed", pack, socket, dir("closed")], "costs"],
    ["core mistaken calls", core, ["scale", "mistaken", pack, socket, dir("mistaken")], "costs"],
    ["core reopen forwarded", core, ["scale", "reopened", pack, socket, dir("reopened")], "costs"],
    ["core audience rows", core, ["scale", "audiences", pack, socket, dir("audiences")], "costs"],
    ["core tampered file", core, ["scale", "tampered", pack, socket, dir("tampered")], "costs"],
    ["core sealed handle", core, ["scale", "handled", pack, socket, dir("handled")], "costs"],
    ["core moved rows", core, ["scale", "moved", pack, socket, dir("moved")], "costs"],
    ["core borne roots", core, ["scale", "borne", pack, socket, dir("borne")], "costs"],
    ["core reseated removal", core, ["scale", "reseated", pack, socket, dir("reseated")], "costs"],
    ["core stale room", core, ["scale", "stale", pack, socket, dir("stale")], "costs"],
    ["core refenced room", core, ["scale", "refenced", pack, socket, dir("refenced")], "costs"],
    ["core removed device", core, ["scale", "unseated", pack, socket, dir("unseated")], "costs"],
    ["core aged store", core, ["scale", "aged", pack, socket, dir("aged")], "costs"],
    ["core unseated record", core, ["scale", "reached", pack, socket, dir("reached")], "costs"],
    ["core rewound calls", core, ["scale", "rewound"], "costs"],
    ["core looked rows", core, ["scale", "looked", pack, socket, dir("looked")], "costs"],
    ["core misplaced rows", core, ["scale", "misplaced", pack, socket, dir("misplaced")], "costs"],
    ["core built keys", core, ["scale", "built", pack, socket, dir("built")], "costs"],
    ["core crowded rows", core, ["scale", "crowded", pack, socket, dir("crowded")], "costs"],
    ["core repointed rows", core, ["scale", "repointed", pack, socket, dir("repointed")], "costs"],
    ["core guessed ids", core, ["scale", "guessed", pack, socket, dir("guessed")], "costs"],
    ["core cleared texts", core, ["scale", "cleared", pack, socket, dir("cleared")], "costs"],
    ["core seeded edits", core, ["scale", "sown", pack, socket, dir("sown")], "costs"],
    ["core late names", core, ["scale", "late", pack, socket, dir("late")], "costs"],
    ["core linked files", core, ["scale", "linked", pack, socket, dir("linked")], "costs"],
    ["core swung pairs", core, ["scale", "swung", pack, socket, dir("swung")], "costs"],
    ["core taken names", core, ["scale", "taken", notes, socket, dir("taken")], "costs"],
    ["core aliased rows", core, ["scale", "aliased", pack, socket, dir("aliased")], "costs"],
    ["core saved names", core, ["scale", "saved", pack, socket, dir("saved")], "costs"],
    ["core overlaid rows", core, ["scale", "overlaid", pack, socket, dir("overlaid")], "costs"],
    ["core spelled reads", core, ["scale", "spelled", pack, socket, dir("spelled")], "costs"],
    ["core trailed close", core, ["scale", "trailed", pack, socket, dir("trailed")], "costs"],
    ["core based edit", core, ["scale", "based", pack, socket, dir("based")], "costs"],
    ["core twice keyed", core, ["scale", "twice", pack, socket, dir("twice")], "costs"],
    ["core restored replay", core, ["scale", "restored", pack, socket, dir("restored")], "costs"],
    ["core own words", core, ["scale", "authored", pack, socket, dir("authored")], "costs"],
    ["core copied replay", core, ["scale", "copied", pack, socket, dir("copied")], "costs"],
    ["core session shape", core, ["scale", "sessioned", pack, socket, dir("sessioned")], "costs"],
    ["core dormant reads", core, ["scale", "dormant", pack, socket, dir("dormant")], "costs"],
    ["core carried calls", core, ["scale", "carried", pack, socket, dir("carried")], "costs"],
    ["core crossed calls", core, ["scale", "crossed", pack, socket, dir("crossed")], "costs"],
    [
      "core recovered answers",
      core,
      ["scale", "recovered", pack, socket, dir("recovered")],
      "costs",
    ],
    ["core pushed keystroke", core, ["scale", "pushed", pack, socket, dir("pushed")], "costs"],
    ["core query set", core, ["scale", "queried", pack, socket, dir("queried")], "costs"],
    ["core answered pushes", core, ["scale", "answered", pack, socket, dir("answered")], "costs"],
    ["core unrelated writes", core, ["scale", "watched", pack, dir("watched")], "costs"],
    ["core search pages", core, ["scale", "searched", pack, dir("searched")], "costs"],
    ["core walked rows", core, ["scale", "walked", pack, dir("walked")], "costs"],
  ];
};

/** Whether `row` is in the rows the run was asked for. */
const wanted = (row: Row, groups: ReadonlySet<Group>): boolean =>
  groups.has(row[3]) || (groups.has("fast") && FAST.has(row[0]));

/**
 * The rows of the table the run asked for, each a harness of its domain's bench binary
 * (`bench/*`) or of the TypeScript port (`bench/walker.ts`) run in turn over the artifacts its
 * arguments name. Each harness's temporary directory is the run's own: the harnesses name their
 * stores by gate alone, so two runs sharing one write into each other's stores. Each harness's
 * own verdicts are appended to `PREFIX.gates.txt` once, as it ends, so a run stopped midway keeps
 * every harness it finished.
 */
const tableRows = async (prefix: string, groups: ReadonlySet<Group>): Promise<Ran[]> => {
  const asked = rowsOf(PLACED).filter((row) => wanted(row, groups));
  if (asked.length === 0) return [];
  const names = new Set(asked.map(([name]) => name));
  const uses = (placed: string): boolean =>
    asked.some(([, , args]) => args.some((arg) => arg.includes(placed)));
  await workspace.cargo(
    "-p",
    "bench-store",
    "-p",
    "bench-driver",
    "-p",
    "bench-merge",
    "-p",
    "bench-core",
    "--profile",
    "trace",
  );
  const stores = mkdtempSync(join(workspace.scratch, "gates-"));
  const temporary = join(stores, "temporary");
  mkdirSync(temporary);
  try {
    const venue: Venue = {
      stores,
      pack: uses(PLACED.pack) ? await linearPack() : "",
      notes: uses(PLACED.notes) ? await notesPack(stores) : "",
      socket: uses(PLACED.socket) ? (await oracleBuild()).socket : "",
      walker: uses(PLACED.walker) ? await walkerBuild() : "",
      platform: uses(PLACED.platform) ? await platformBuild() : "",
    };
    rmSync(at(prefix, "gates.txt"), { force: true });
    const ran: Ran[] = [];
    for (const [name, program, args] of rowsOf(venue)) {
      if (!names.has(name)) continue;
      console.log(`gate row: ${name}`);
      const one: Ran = {
        harness: name,
        prints: REPORTS.has(name) ? "report" : "gates",
        ...workspace.outcome(program, args, { TMPDIR: temporary }),
      };
      ran.push(one);
      appendFileSync(at(prefix, "gates.txt"), verdicts(new Scale([one])));
    }
    return ran;
  } finally {
    rmSync(stores, { recursive: true, force: true });
  }
};

/** `scale`'s table of gates and the failures they make, as `PREFIX.gates.txt` holds them. */
const verdicts = (scale: Scale): string => {
  const failures = scale.failures;
  return failures.length === 0
    ? `${scale.table.text}\n`
    : `${scale.table.text}\n${failures.join("\n")}\n`;
};

/**
 * The gates: every row's `gate` lines in one table, and any red gate, harness that broke or
 * listed red no longer red (bench/oracle/reds/) fails the bench.
 */
const gatesRace = async (prefix: string, groups: ReadonlySet<Group>): Promise<void> => {
  const failures: string[] = [];
  if (groups.has("parity")) failures.push(...(await parityRace(prefix)));
  if (groups.has("slow")) failures.push(...(await foldGate(prefix)));
  if (groups.has("host")) failures.push(...(await hostRace(prefix)));
  if (groups.has("peer")) failures.push(...(await peerRace()));
  if (groups.has("nearby")) failures.push(...(await nearbyRace()));
  if (groups.has("browser")) failures.push(...(await browserRace()));
  if (groups.has("staged")) failures.push(...(await stagedRace()));
  const carried = groups.has("carried") ? await carriedRace() : undefined;
  const ran = await tableRows(prefix, groups);
  if (carried !== undefined) ran.push(carried);
  if (groups.has("enterprise")) ran.push(enterpriseRace(prefix));
  if (ran.length > 0) {
    const scale = new Scale(ran);
    const whole = at(prefix, "gates.txt.whole");
    writeFileSync(whole, verdicts(scale));
    renameSync(whole, at(prefix, "gates.txt"));
    console.log(scale.table.text);
    if (scale.listed.length > 0)
      console.log(`listed reds (bench/oracle/reds/):\n${scale.listed.join("\n")}`);
    failures.push(...scale.failures);
  }
  fail("the gates are red", failures);
};

/** The relay's buffer, hostile bytes and socket, and a room's overlay: each exits 0 holding. */
const peerRace = async (): Promise<string[]> => {
  await workspace.cargo("-p", "bench-peer", "--profile", "trace");
  const peer = built("bench-peer");
  const stores = mkdtempSync(join(workspace.scratch, "link-"));
  const red: string[] = [];
  try {
    for (const args of [["link", "all", stores], ["fingers"]]) {
      const code = await workspace.run(peer, args, { cwd: workspace.root });
      if (code !== 0) red.push(`bench-peer ${args[0] ?? ""} exited ${code}`);
    }
  } finally {
    rmSync(stores, { recursive: true, force: true });
  }
  return red;
};

/**
 * The programs of a Node or Bun process over the addon built with the bench's counters: the
 * `panicked` row (bench/panicked.ts), the host loop's pass panicking, red where the process ends by
 * the panic or any answer differs from docs/spec/runtime/host.yaml, Failed and Closed; and the
 * `listened` row (bench/listened.ts), red where the core of a store that reopened in place has no
 * endpoint (docs/spec/storage/end.md, Reopen). Then the S1 slot gate
 * (docs/spec/sync/keys.yaml, Slot) in each browser's store worker on the WASM module, each
 * browser's report `PREFIX.BROWSER.json`. A Node or Bun store's slot is the host's.
 */
const hostRace = async (prefix: string): Promise<string[]> => {
  const red: string[] = [];
  const runtime = values.host === "bun" ? "bun" : "node";
  await workspace.cargo("-p", "node", "--features", "heap", "--profile", "trace");
  const library = join(
    workspace.target,
    "trace",
    process.platform === "darwin" ? "libnode.dylib" : "libnode.so",
  );
  const invariant = { kind: "code", code: "EMBEDDED_INVARIANT" };
  const programs = {
    panicked: {
      before: { kind: "answered" },
      panicked: invariant,
      after: invariant,
      closed: invariant,
      reopened: { kind: "answered" },
    },
    listened: { before: true, after: true },
  };
  for (const [program, answers] of Object.entries(programs)) {
    const dir = mkdtempSync(join(tmpdir(), `bench-${program}-`));
    const bundle = join(dir, `${program}.mjs`);
    try {
      await workspace.must(workspace.bin("esbuild"), [
        join(workspace.package, `bench/${program}.ts`),
        "--bundle",
        "--platform=node",
        "--format=esm",
        `--outfile=${bundle}`,
      ]);
      const child = spawnSync(runtime, [bundle, library, dir], { encoding: "utf8" });
      const line = child.stdout.trim().split("\n").at(-1) ?? "";
      if (child.status !== 0 || line !== JSON.stringify(answers))
        red.push(
          `${program} ${runtime}: exited ${child.status}, answered ${line}\n${child.stderr.split("\n").slice(0, 6).join("\n")}`,
        );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }
  return [...red, ...(await slotRace(at(prefix, "slot")))];
};

const slotRace = async (prefix: string): Promise<string[]> => {
  const red: string[] = [];
  await workspace.must(workspace.vp, ["pack"], { cwd: workspace.package });
  await workspace.build("wasm");
  await deviceArtifacts();
  for (const browser of list(values.browsers) ?? ["chromium", "webkit"]) {
    const code = await workspace.run(
      workspace.vp,
      [
        "test",
        "run",
        "--config",
        "bench/vite.config.ts",
        "--project",
        `slot-${browser}`,
        "--disableConsoleIntercept",
      ],
      {
        cwd: workspace.package,
        env: workspace.environment({ EMBEDDED_SLOT_OUT: at(prefix, `${browser}.json`) }),
      },
    );
    if (code !== 0) red.push(`the slot gate failed in ${browser}`);
  }
  return red;
};

/** A Chromium and a WebKit device linking by key through a local relay and a gated relay, and the
 * browser module's allocations a relayed frame (docs/spec/sync/peers.yaml, Book, Advertised and
 * Dialed). */
const nearbyRace = async (): Promise<string[]> => {
  await workspace.cargo("-p", "bench-peer", "--profile", "trace");
  await workspace.build("wasm");
  await workspace.build("wasm", "--heap");
  await workspace.must(workspace.vp, ["build", "--config", "bench/relayed.config.ts"], {
    cwd: workspace.package,
  });
  const passed = await new NearbyCheck(
    built("bench-peer"),
    cached("relayed-build"),
    join(workspace.package, "dist/wasm"),
    join(workspace.target, "heap/wasm"),
  ).run();
  return passed ? [] : ["nearby failed"];
};

/** The browser rows' page: the bench's application built over the packed browser entry. */
const tabsBuild = async (): Promise<string> => {
  await workspace.must(workspace.vp, ["pack"], { cwd: workspace.package });
  await workspace.build("wasm");
  await deviceArtifacts();
  await workspace.must(workspace.vp, ["build", "--config", "bench/tabs.config.ts"], {
    cwd: workspace.package,
  });
  return cached("tabs-build");
};

/** Two Chromium devices and a WebKit device typing into one note of the bench's application on a
 * private local backend (bench/runner/typists.ts). */
const browserRace = async (): Promise<string[]> => {
  const passed = await new TypistsCheck(
    await tabsBuild(),
    workspace.bin("convex"),
    join(workspace.package, "bench/linear/convex"),
    cached(""),
  ).run();
  return passed ? [] : ["browser failed"];
};

/** What a sealed call waiting for its keys leaves in a page's localStorage
 * (bench/runner/staged.ts). */
const stagedRace = async (): Promise<string[]> => {
  const passed = await new StagedCheck(
    await tabsBuild(),
    workspace.bin("convex"),
    join(workspace.package, "bench/linear/convex"),
    cached(""),
  ).run();
  return passed ? [] : ["staged failed"];
};

/** Who runs the call an ended signed-in page left staged (bench/runner/carried.ts). */
const carriedRace = async (): Promise<Ran> =>
  await new CarriedCheck(
    await tabsBuild(),
    workspace.bin("convex"),
    join(workspace.package, "bench/linear/convex"),
    cached(""),
  ).run();

/**
 * The notes demo at enterprise scale on a private local backend (bench/scale.ts): each size axis
 * at N and at 10N, each operation's counted work a unit a `gate` line that is red where it grows
 * more than twofold. Bulk seeded, and the web demo's space at 1,000 and 10,000 pages, so a list
 * held while its space grows meets the rate a team's import writes at.
 */
const enterpriseRace = (prefix: string): Ran => {
  const axes = list(values.axes);
  const ran = workspace.outcome("node", [
    "--import",
    join(workspace.package, "bench/scale/hook.ts"),
    join(workspace.package, "bench/scale.ts"),
    ...(axes === undefined ? [] : ["--axes", axes.join(",")]),
    "--bulk",
    "--web",
    "1000,10000",
    "--out",
    relative(workspace.root, resolve(dirname(prefix), "scale")),
  ]);
  process.stdout.write(ran.output);
  return { harness: "enterprise scale", prints: "gates", ...ran };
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
  if (values.race === "oracle") return oracleRace(out("oracle"));
  if (values.race === "gates") {
    const named = list(values.rows) ?? DEFAULT;
    const groups = new Set<Group>();
    for (const name of named) {
      const group = GROUPS.find((each) => each === name);
      if (group === undefined) throw new Error(`--rows is ${GROUPS.join(", ")}, not ${name}`);
      groups.add(group);
    }
    return gatesRace(out("gates"), groups);
  }
  throw new Error(`--race is oracle or gates, not ${values.race}`);
};

try {
  await main();
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exitCode = 1;
}
