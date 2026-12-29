/**
 * The bench's one command (`node packages/embedded/bench/run.ts --help`): the seeded whole-system
 * oracle and the deterministic gates. SPEC.md specifies them; each report lands under
 * `target/bench`.
 */
import { mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";
import { parseArgs } from "node:util";

import { signingKey } from "./benchkey.ts";
import { Oracle, type Port } from "./runner/oracle.ts";
import { type Ran, Scale } from "./runner/scale.ts";
import { Workspace } from "./runner/workspace.ts";

const HELP = `node packages/embedded/bench/run.ts --race oracle|gates [options]   (lists are comma-separated)

  --race oracle             the growth sweep on the deployment (bench/oracle) and on the device
                            (bench-store twin growth), the device's tail gate (twin tails), its
                            vector search held to the reference (twin vectors), its
                            room counts (twin rooms), its outbox under a failed handed sync
                            (twin handed), and
                            --n histories from --seed of the notes demo's room world drawn on two
                            members' real cores (bench-core scale oracle)
  --race gates              the gates only a count, a byte or a second port can fail, one table
                            failing on any red: the rows of --rows
  --rows R,...              with --race gates; default parity
                              relaid      a sealed call laid before its account is read, its pack
                                          replaced by one that lacks the function, an action
                                          in flight as its pack is replaced or dropped, and a
                                          waiting mutation with no pack (bench-core scale
                                          relaid)
                              cleared     a device's watches of the deployment's copy and of a
                                          local row, through its clear, and its keys through a
                                          failed read over a keyring answer, a mutation through
                                          a failed read in any store step of the replication
                                          driver, and a write waiting on a sender record
                                          (bench-core scale cleared)
                              files       a device's action or mutation deletes a stored file,
                                          returning or throwing after, a replicated mutation's
                                          delete and revision of a local row, and a component's
                                          delete past its read limit (bench-core scale files)
                              outrun      a device's write of a held field that moved from the
                                          value it was born from, its chunks unlanded (bench-core
                                          scale outrun)
                              switching   a device's actions and mutations asked while its
                                          provider reads a new token, by the order of the
                                          frames they leave in (bench-core scale switching)
                              created     a device's watches under the id its own mutation
                                          returned, before and after the deployment answers it
                                          (bench-core scale created)
                              unsent      a device's lists through its restart over
                                          writes it has not sent (bench-core scale unsent)
                              unheld      a block split and moved before its split's push
                                          settles (bench-core scale unheld)
                              streams     a write in each of 101 rooms two members share,
                                          over the two devices' own endpoints, a room
                                          named by a device not in it, a member removed by
                                          a device off the deployment, and a frame of an
                                          unseated author beside a forged one (bench-core
                                          scale streams)
                              unreturned  a Node device's own run of an access-checking query
                                          under a held write, with and without the row it
                                          checks (bench/unreturned.ts)
                              parity      the merge engine's two ports, its searches, and the keyed
                                          register against its Lean oracle
                              enterprise  the notes demo at enterprise scale on a private local
                                          backend, each size axis at N and at 10N (bench/scale.ts)
  --side deployment|device  with --race oracle: one side alone (default both)
  --n N                     with --race oracle the histories (default 300)
  --seed N                  with --race oracle the first history's (default 1)
  --axes A,...              with --rows enterprise: pages, blocks, history, spaces, devices, web
  --out PREFIX              report prefix (default target/bench/<race>)`;

const GROUPS = [
  "parity",
  "relaid",
  "cleared",
  "files",
  "outrun",
  "switching",
  "created",
  "unheld",
  "unsent",
  "streams",
  "unreturned",
  "enterprise",
] as const;
type Group = (typeof GROUPS)[number];
const DEFAULT: readonly Group[] = ["parity"];

const workspace = new Workspace();

const { values } = parseArgs({
  options: {
    race: { type: "string" },
    rows: { type: "string" },
    axes: { type: "string" },
    seed: { type: "string" },
    side: { type: "string" },
    n: { type: "string" },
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

/** The pack `name` of the application at `app` in `stores`, compiled as a native build compiles
 * it and signed with the bench's key. */
const packed = async (stores: string, app: string, name: string): Promise<string> => {
  const key = join(stores, `${name}.pem`);
  writeFileSync(key, signingKey, { mode: 0o600 });
  await workspace.must(
    "node",
    [
      join(workspace.package, "dist/internal/platform.mjs"),
      "pack",
      app,
      stores,
      name,
      "--convex",
      "convex",
      "--local",
      "local",
    ],
    { env: workspace.environment({ CONVEX_EMBEDDED_SIGNING_KEY_FILE: key }) },
  );
  return join(stores, `${name}.pack`);
};

/** The notes demo's pack in `stores`, after what it is compiled with is built. */
const notesPack = async (stores: string): Promise<string> => {
  await workspace.must(workspace.vp, ["run", "build:ts"], { cwd: workspace.package });
  await deviceArtifacts();
  return packed(stores, join(workspace.root, "demos/notes"), "notes");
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
    for (const arm of ["growth", "tails", "copies", "vectors", "retired", "rooms", "handed"])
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
 * The chunk core's gates (`bench/merge/src/merge/chunk.rs`): the adversarial search, the marks
 * search, the hostile span, a mark's documents a check, typing's and the containers' documents a
 * check and a fold, the lists search, the trees' and the keyed values' searches and documents an
 * op, every kind's render and diff through its field's containers, a return by hand, the kinds
 * search, and the keyed register of the Lean oracle (`lean/Oracle/Register.lean`). Answers each red
 * gate.
 */
const chunkParity = async (prefix: string, say: string[]): Promise<string[]> => {
  const harness = built("bench-merge");
  const red: string[] = [];
  const gates = [
    ["search", "500"],
    ["marks", "500"],
    ["ahead"],
    ["lists", "500"],
    ["trees", "300"],
    ["keyed", "300"],
    ["keyedhostile"],
    ["kinds", "100"],
  ];
  const ran = gates.map((args) => workspace.job(harness, ["merge", "chunk", ...args]));
  for (const [place, args] of gates.entries()) {
    const done = await ran[place];
    if (done === undefined) continue;
    writeFileSync(at(prefix, `chunk-${args.join("-")}.jsonl`), done.output);
    say.push(done.output.trim());
    if (done.code !== 0) red.push(`chunk ${args.join(" ")} exited ${done.code}`);
  }
  // The drawn trace's first sequences are the oracle's `nested` ones: strips under a strip that
  // outranks them.
  const oracle = new Oracle(workspace, "register");
  const lean = join(workspace.root, "lean");
  const drawn = at(prefix, "register-drawn-source.json");
  oracle.draw(1, 100, drawn);
  const ports: Port[] = [{ name: "rust", program: harness, args: ["merge", "chunk", "oracle"] }];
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

/** The audience fold (`bench-core standing oracle`) and its staging (`bench-core standing staged`),
 * each also through the component's module over lent rows (`--lent`), against the Lean oracles of who stands (`lean/Oracle/Standing.lean`, `lean/Oracle/Staged.lean`),
 * each over its named traces and a drawn one. Answers each red gate. */
const standingParity = (prefix: string): string[] =>
  (
    [
      ["standing", "oracle"],
      ["staged", "staged"],
    ] as const
  ).flatMap(([domain, verb]) => {
    const oracle = new Oracle(workspace, domain);
    const drawn = at(prefix, `${domain}-drawn-source.json`);
    oracle.draw(1, 100, drawn);
    const ports: Port[] = [
      { name: "rust", program: built("bench-core"), args: ["standing", verb] },
      { name: "lent", program: built("bench-core"), args: ["standing", verb, "--lent"] },
    ];
    return [
      ["named", join(workspace.root, `lean/fixtures/${domain}.json`)],
      ["drawn", drawn],
    ].flatMap(([trace = "", source = ""]) =>
      oracle
        .compare(trace, source, at(prefix, `${domain}-${trace}.json`), ports, false)
        .flatMap((parity) => parity.red),
    );
  });

/** The chunk core's parity between the Rust and TypeScript ports over the
 * engine's laws, and the audience fold's and the outcome's ports against their Lean oracles. */
const parityRace = async (prefix: string): Promise<string[]> => {
  await workspace.cargo("-p", "bench-merge", "-p", "bench-core", "--profile", "trace");
  const chunked: string[] = [];
  const chunk = await chunkParity(prefix, chunked);
  for (const line of chunked) console.log(line);
  return [...chunk, ...standingParity(prefix)];
};

/** The `unreturned` gate (`bench/unreturned.ts`): a Node device against the deployment's socket,
 * on the addon `CONVEX_EMBEDDED_NATIVE` names, else the checkout's. */
const unreturnedRace = async (): Promise<Ran> => {
  await workspace.must(workspace.vp, ["run", "build:ts"], { cwd: workspace.package });
  await deviceArtifacts();
  // The application's build writes the `_embedded/` the socket's build reads.
  await workspace.must(workspace.vp, ["build", "--config", "bench/node.config.ts"], {
    cwd: workspace.package,
  });
  const { socket } = await oracleBuild();
  const stores = mkdtempSync(join(workspace.scratch, "unreturned-"));
  try {
    const ran = workspace.outcome("node", [
      cached("linear-node-build/unreturned.mjs"),
      socket,
      stores,
    ]);
    process.stdout.write(ran.output);
    return { harness: "unreturned", ...ran };
  } finally {
    rmSync(stores, { recursive: true, force: true });
  }
};

/** A `bench-core scale` gate over the packs `packs` places in its stores directory, which it is
 * also handed. */
const coreRace = async (
  harness:
    | "relaid"
    | "cleared"
    | "files"
    | "outrun"
    | "switching"
    | "created"
    | "unheld"
    | "unsent"
    | "streams",
  packs: (stores: string) => Promise<string[]>,
): Promise<Ran> => {
  await workspace.cargo("-p", "bench-core", "--profile", "trace");
  const stores = mkdtempSync(join(workspace.scratch, `${harness}-`));
  try {
    const args = ["scale", harness, ...(await packs(stores)), stores];
    const ran = workspace.outcome(built("bench-core"), args);
    process.stdout.write(ran.output);
    return { harness, ...ran };
  } finally {
    rmSync(stores, { recursive: true, force: true });
  }
};

/** The bench application's pack in `stores`. */
const linearPack = (stores: string): Promise<string> =>
  packed(stores, join(workspace.package, "bench/linear"), "contract");

/** The `relaid` gate (`bench-core scale relaid`): the notes demo's pack, and after it the bench
 * application's, which has no `spaces:create`. */
const relaidRace = (): Promise<Ran> =>
  coreRace("relaid", async (stores) => [await notesPack(stores), await linearPack(stores)]);

/** The `cleared` gate (`bench-core scale cleared`): the notes demo's pack, the bench
 * application's and the deployment's socket they run against. */
const clearedRace = (): Promise<Ran> =>
  coreRace("cleared", async (stores) => [
    await notesPack(stores),
    await linearPack(stores),
    (await oracleBuild()).socket,
  ]);

/** The `files` gate (`bench-core scale files`): the bench application's pack, built as
 * {@link notesPack} builds what it compiles with. */
const filesRace = (): Promise<Ran> =>
  coreRace("files", async (stores) => {
    await workspace.must(workspace.vp, ["run", "build:ts"], { cwd: workspace.package });
    await deviceArtifacts();
    return [await linearPack(stores)];
  });

/** The bench application's pack, built as {@link filesRace} builds it, and its deployment's
 * socket. */
const linearDeployed = async (stores: string): Promise<string[]> => {
  await workspace.must(workspace.vp, ["run", "build:ts"], { cwd: workspace.package });
  await deviceArtifacts();
  return [await linearPack(stores), (await oracleBuild()).socket];
};

/** The `outrun` gate (`bench-core scale outrun`) over {@link linearDeployed}. */
const outrunRace = (): Promise<Ran> => coreRace("outrun", linearDeployed);

/** The `switching` gate (`bench-core scale switching`) over {@link linearDeployed}. */
const switchingRace = (): Promise<Ran> => coreRace("switching", linearDeployed);

const createdRace = (): Promise<Ran> =>
  coreRace("created", async (stores) => [await notesPack(stores), (await oracleBuild()).socket]);

/** The `unheld` gate (`bench-core scale unheld`), over what {@link createdRace} runs on. */
const unheldRace = (): Promise<Ran> =>
  coreRace("unheld", async (stores) => [await notesPack(stores), (await oracleBuild()).socket]);

/** The `unsent` gate (`bench-core scale unsent`): the notes demo's pack, and after it what
 * {@link linearDeployed} places. */
const unsentRace = (): Promise<Ran> =>
  coreRace("unsent", async (stores) => [
    await notesPack(stores),
    ...(await linearDeployed(stores)),
  ]);

/** The `streams` gate (`bench-core scale streams`): the notes demo's pack and the deployment's
 * socket it runs against. */
const streamsRace = (): Promise<Ran> =>
  coreRace("streams", async (stores) => [await notesPack(stores), (await oracleBuild()).socket]);

/** `scale`'s table of gates and the failures they make, as `PREFIX.gates.txt` holds them. */
const verdicts = (scale: Scale): string => {
  const failures = scale.failures;
  return failures.length === 0
    ? `${scale.table.text}\n`
    : `${scale.table.text}\n${failures.join("\n")}\n`;
};

/**
 * The gates: every row's `gate` lines in one table, and any red gate or harness that broke
 * fails the bench.
 */
const gatesRace = async (prefix: string, groups: ReadonlySet<Group>): Promise<void> => {
  const failures: string[] = [];
  if (groups.has("parity")) failures.push(...(await parityRace(prefix)));
  const ran: Ran[] = [];
  if (groups.has("relaid")) ran.push(await relaidRace());
  if (groups.has("cleared")) ran.push(await clearedRace());
  if (groups.has("files")) ran.push(await filesRace());
  if (groups.has("outrun")) ran.push(await outrunRace());
  if (groups.has("switching")) ran.push(await switchingRace());
  if (groups.has("created")) ran.push(await createdRace());
  if (groups.has("unheld")) ran.push(await unheldRace());
  if (groups.has("unsent")) ran.push(await unsentRace());
  if (groups.has("streams")) ran.push(await streamsRace());
  if (groups.has("unreturned")) ran.push(await unreturnedRace());
  if (groups.has("enterprise")) ran.push(enterpriseRace(prefix));
  if (ran.length > 0) {
    const scale = new Scale(ran);
    const whole = at(prefix, "gates.txt.whole");
    writeFileSync(whole, verdicts(scale));
    renameSync(whole, at(prefix, "gates.txt"));
    console.log(scale.table.text);
    failures.push(...scale.failures);
  }
  fail("the gates are red", failures);
};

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
  return { harness: "enterprise scale", ...ran };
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
