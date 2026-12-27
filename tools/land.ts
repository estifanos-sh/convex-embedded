// Lands reviewed commits on main (`lanes-and-landing`): refuses a batch that breaks a landing rule,
// stacks it on main, regenerates, runs the checks and, when all are green, moves main,
// pushes it to origin and mirrors it to GitHub. Where main moved meanwhile, it restacks and pushes
// again, checking again only where the commits that arrived share an area with the batch.
//
//   node tools/land.ts <commits, oldest first>
//
// A second call while one runs waits its turn. A red batch leaves main where it was.
import { execFileSync, spawn, spawnSync } from "node:child_process";
import {
  closeSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { availableParallelism, tmpdir, totalmem } from "node:os";
import { dirname, join, resolve } from "node:path";

const GITHUB = "https://github.com/estifanos-sh/convex-embedded.git";
const WIRE = "crates/storage/src/contract.rs";
const LAYOUTS = [
  "crates/storage/src/keyspace/records.txt",
  "crates/storage/src/types/push.rs",
  "crates/seal/src/layout.rs",
];
const TITLE = 72;
const ROUNDS = 5;

interface Step {
  name: string;
  command: string[];
  cwd?: string;
}

const PACKAGE = "packages/embedded";
const TYPESCRIPT: Step[] = [
  { name: "fmt", command: ["cargo", "fmt", "--check"] },
  { name: "pack", command: ["vp", "pack"], cwd: PACKAGE },
  { name: "check", command: ["vp", "check"] },
  { name: "shape", command: ["pnpm", "exec", "vp", "run", "shape"] },
  { name: "spec", command: ["vp", "run", "spec"] },
  { name: "dead", command: ["vp", "run", "dead"] },
  { name: "dupes", command: ["vp", "run", "dupes"] },
];
const RUST: Step[] = [
  { name: "cargo", command: ["cargo", "check", "--workspace", "--all-targets", "--locked"] },
  { name: "shipped", command: ["cargo", "check", "-p", "host", "-p", "node"] },
  {
    name: "clippy",
    command: [
      "cargo",
      "clippy",
      ..."kernel remote storage bench-core bench-store lsm sequence runtime value"
        .split(" ")
        .flatMap((crate) => ["-p", crate]),
      "--all-features",
    ],
  },
  {
    name: "android",
    command: ["cargo", "check", "-p", "lsm", "-p", "value", "--target", "aarch64-linux-android"],
  },
];
/** Paths the generator reads nothing of: guidance and the docs outside the spec. */
const PROSE = /^(\.agents\/|\.claude\/|docs\/(?!spec\/)|[^/]+\.md$)/;
/** The crate or package a path is in. */
const AREA =
  /^(crates\/[^/]+|packages\/platforms\/[^/]+|(packages|demos|bench)\/[^/]+|tools|lean)\//;
/** A file at the root that every crate or package builds with. */
const SHARED = /^[^/]+\.(json|toml|ya?ml|lock|ts)$/;
const LEAN: Step = { name: "lean", command: ["vp", "run", "lean"] };
/** Each runs beside the others, and only where the batch changed a file it reads. */
const READERS: (Step & { reads: RegExp })[] = [
  {
    name: "engines",
    command: ["vp", "run", "engines"],
    reads:
      /(^|\/)Cargo\.(toml|lock)$|^(packages\/(embedded\/src|swift|kotlin|platforms)|demos\/notes)\//,
  },
  {
    name: "bans",
    command: ["vp", "run", "bans"],
    reads: /(^|\/)(Cargo\.(toml|lock)|deny\.toml)$/,
  },
  { name: "deps", command: ["vp", "run", "deps"], reads: /(^|\/)Cargo\.toml$|\.rs$/ },
];

/** The memory this process may use, in GiB: the machine's, or less where a control group says. */
const memory = (): number => {
  let bytes = totalmem();
  // A limit on a group above this process's kills it too, and Node reads only its own group's.
  const own = existsSync("/proc/self/cgroup")
    ? readFileSync("/proc/self/cgroup", "utf8").trim().split(":").at(-1)
    : undefined;
  for (let group = join("/sys/fs/cgroup", own ?? ""); group !== "/"; group = dirname(group)) {
    const limit = join(group, "memory.max");
    // An unlimited group says `max`.
    if (existsSync(limit)) bytes = Math.min(bytes, Number(readFileSync(limit, "utf8")) || bytes);
  }
  return bytes / 2 ** 30;
};

// What the compilers take, measured: one cargo job under 2 GiB and eight together under 4; one Lean
// module under 3 and eight together under 10.
const CARGO_GIB = 2;
const CARGO_TOGETHER_GIB = 0.5;
const LEAN_GIB = 3;
const cores = availableParallelism();
const held = memory();
const cargoJobs = Math.max(1, Math.min(cores, Math.floor(held / CARGO_GIB)));
// Lean proves beside cargo, in what cargo's jobs leave.
const leanJobs = Math.max(
  1,
  Math.min(cores, Math.floor((held - cargoJobs * CARGO_TOGETHER_GIB) / LEAN_GIB)),
);
// The two chains run at once, each in order.
const CHECKS: Step[][] = [[...TYPESCRIPT, LEAN], RUST];

const root = resolve(import.meta.dirname, "..");
const target = resolve(root, process.env.CARGO_TARGET_DIR ?? "target");
const logs = join(target, "land");
const env = {
  ...process.env,
  // sccache's cache keys strip the checkout path; the landing builds without it.
  RUSTC_WRAPPER: "",
  CARGO_BUILD_JOBS: String(cargoJobs),
  // `vite.config.ts` passes this through to `lake`.
  LEAN_NUM_THREADS: String(leanJobs),
};
const times: [stage: string, seconds: number][] = [];

const run = (command: string, args: string[], cwd = root): string =>
  execFileSync(command, args, {
    cwd,
    encoding: "utf8",
    maxBuffer: 1 << 28,
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();

const jj = (...args: string[]): string => run("jj", ["--no-pager", "--color=never", ...args]);
const git = (...args: string[]): string => run("git", args);
const logged = (revisions: string, template: string): string[] =>
  jj("log", "--no-graph", "--reversed", "-r", revisions, "-T", `${template} ++ "\\n"`)
    .split("\n")
    .filter(Boolean);
const commitId = (revision: string): string => logged(revision, "commit_id")[0];
const lines = (text: string): string[] => text.split("\n").filter(Boolean);
const changed = (from: string, to: string): string[] =>
  lines(git("diff", "--name-only", "--no-renames", from, to));

/** Run one step, its output in `target/land/<name>.log`; answer whether it passed. */
const step = async ({ name, command, cwd = "." }: Step): Promise<boolean> => {
  const started = Date.now();
  const log = openSync(join(logs, `${name}.log`), "w");
  const passed = await new Promise<boolean>((done) => {
    const child = spawn(command[0], command.slice(1), {
      cwd: join(root, cwd),
      env,
      stdio: ["ignore", log, log],
    });
    child.once("error", () => done(false));
    child.once("close", (code) => done(code === 0));
  });
  closeSync(log);
  times.push([name, (Date.now() - started) / 1000]);
  process.stdout.write(`${name} ${passed ? "ok" : "RED"}\n`);
  return passed;
};

/** One batch at a time on this machine: the lock is held until this process ends. */
const turn = (): void => {
  const lock = openSync(join(tmpdir(), "convex-embedded-land.lock"), "w");
  const flock = (...args: string[]): number | null =>
    spawnSync("flock", [...args, "3"], { stdio: ["ignore", "inherit", "inherit", lock] }).status;
  if (flock("-n") === 0) return;
  process.stdout.write("waiting for the batch ahead\n");
  if (flock() !== 0) throw new Error("could not take the landing lock");
};

/** The landing rules a commit breaks by its message alone. */
const messageRefusals = (commit: string): string[] => {
  const message = jj("log", "--no-graph", "-r", commit, "-T", "description");
  const [title = ""] = message.split("\n");
  const rounds = Math.max(
    0,
    ...[...message.matchAll(/^Review: *(\d+)/gm)].map((m) => Number(m[1])),
  );
  return [
    title.length > TITLE && `its title is ${title.length} characters, over ${TITLE}`,
    /^co-authored-by:/im.test(message) && "it has a co-author trailer",
    rounds >= ROUNDS && `it has had ${rounds} review rounds: the design is wrong, redo it`,
  ].flatMap((broken) => (broken ? [`${commit.slice(0, 12)} ${title}: ${broken}`] : []));
};

/** Keep both sides of every conflict in `path` whose sides only add lines. */
const unite = (path: string): void => {
  const out: string[] = [];
  let side: "outside" | "marker" | "added" | "diffed" = "outside";
  for (const line of readFileSync(path, "utf8").split("\n")) {
    if (line.startsWith("<<<<<<< ")) side = "marker";
    else if (side === "outside") out.push(line);
    else if (line.startsWith(">>>>>>> ")) side = "outside";
    else if (line.startsWith("+++++++ ")) side = "added";
    else if (line.startsWith("%%%%%%% ")) side = "diffed";
    else if (line.startsWith("\\\\\\\\\\\\\\")) continue;
    else if (side === "diffed" && line.startsWith("-")) return;
    else out.push(side === "diffed" ? line.slice(1) : line);
  }
  writeFileSync(path, out.join("\n"));
};

const generated = (revision: string, path: string): boolean => {
  // The duplication baselines are saved again from the stacked tree.
  if (/(^|\/)(_generated|_embedded)\/|^tools\/dupes\//.test(path)) return true;
  const shown = spawnSync("git", ["show", `${revision}:${path}`], {
    cwd: root,
    encoding: "utf8",
    maxBuffer: 1 << 28,
  });
  return /^\S{1,3} Generated by tools\//.test(shown.stdout ?? "");
};

/**
 * Resolve what needs no judgment in a conflicted change: a generated file takes `base`'s copy,
 * which the generator rewrites, and additions beside each other are both kept.
 */
const settle = (base: string, change: string): void => {
  jj("new", change);
  const listed = spawnSync("jj", ["resolve", "--list"], { cwd: root, encoding: "utf8" });
  for (const line of lines(listed.stdout)) {
    const path = line.replace(/\s+\S+-sided conflict.*$/, "");
    if (generated(base, path)) jj("restore", "--from", base, `root-file:"${path}"`);
    else unite(join(root, path));
  }
  jj("squash", "--use-destination-message", "--into", change);
};

/** Duplicate `commits` onto `base`, each on the one before; answer their changes, oldest first. */
const stack = (base: string, commits: string[]): string[] => {
  const changes: string[] = [];
  for (const commit of commits) {
    const out = spawnSync("jj", ["duplicate", commit, "--onto", changes.at(-1) ?? base], {
      cwd: root,
      encoding: "utf8",
    });
    const change = /Duplicated \S+ as (\S+)/.exec(out.stderr)?.[1];
    if (change === undefined) throw new Error(`jj duplicate ${commit}: ${out.stderr}`);
    changes.push(change);
  }
  for (const change of changes) {
    if (logged(`${change} & conflicts()`, "commit_id").length > 0) settle(base, change);
  }
  return changes;
};

/** Run the generator on the working copy; answer whether it passed. */
const generate = (): Promise<boolean> =>
  step({ name: "gen", command: ["node", "tools/generate.ts"] });

/** The wire identities and record layouts the working copy holds. */
const contract = (commit?: string): string =>
  [WIRE, ...LAYOUTS]
    .map((path) => {
      const text =
        commit === undefined
          ? readFileSync(join(root, path), "utf8")
          : git("show", `${commit}:${path}`);
      return path === WIRE
        ? lines(text.replace(/=\n\s*/g, "= "))
            .filter((line) => /(WIRE|LINK)_CONTRACT_ID/.test(line))
            .join("\n")
        : text.trim();
    })
    .join("\n");

/**
 * The commits that move the wire or a record layout with neither a change under `lean/` nor a
 * `Model: none, because …` line. Only when the batch as a whole moves one, and only around a
 * commit that could, is a tree generated to tell which.
 */
const unmodelled = async (base: string, commits: string[], tip: string): Promise<string[]> => {
  const stood = contract(base);
  const last = contract(tip);
  if (stood === last) return [];
  const held = new Map([
    [base, stood],
    [commits[commits.length - 1], last],
  ]);
  const at = async (commit: string): Promise<string> => {
    const known = held.get(commit);
    if (known !== undefined) return known;
    jj("new", commit);
    if (!(await generate())) throw new Error(`generate failed at ${commit.slice(0, 12)}`);
    const found = contract();
    jj("abandon", "@");
    held.set(commit, found);
    return found;
  };
  const refused: string[] = [];
  for (const [index, commit] of commits.entries()) {
    const parent = commits[index - 1] ?? base;
    const paths = changed(parent, commit);
    const message = jj("log", "--no-graph", "-r", commit, "-T", "description");
    if (paths.some((path) => path.startsWith("lean/"))) continue;
    if (/^Model: none, because \S/m.test(message)) continue;
    if (!paths.some((path) => !/^(docs|bench|demos|packages\/embedded\/bench)\//.test(path)))
      continue;
    if ((await at(parent)) === (await at(commit))) continue;
    refused.push(
      `${commit.slice(0, 12)} ${message.split("\n")[0]}: it moves the wire or a record layout with neither a change under lean/ nor a "Model: none, because …" line`,
    );
  }
  return refused;
};

/** Lines added and removed from `base` to `tip` in the product, the spec and the bench. */
const net = (base: string, tip: string): string => {
  const counts = { product: [0, 0], spec: [0, 0], bench: [0, 0] };
  for (const line of lines(git("diff", "--numstat", "--no-renames", base, tip))) {
    const [added, removed, path] = line.split("\t");
    // A binary file has no lines, and a removed one is only in `base`.
    if (added === "-" || generated(tip, path) || generated(base, path)) continue;
    const kind = /^(packages\/embedded\/)?bench\//.test(path)
      ? "bench"
      : /^(crates|packages)\//.test(path)
        ? "product"
        : path.startsWith("docs/spec/")
          ? "spec"
          : undefined;
    if (kind === undefined) continue;
    counts[kind][0] += Number(added);
    counts[kind][1] += Number(removed);
  }
  return Object.entries(counts)
    .map(([kind, [added, removed]]) => {
      const change = added - removed;
      return `${kind} +${added} -${removed} (net ${change > 0 ? "+" : ""}${change})`;
    })
    .join(", ");
};

/**
 * Publish origin's main on GitHub with the session and co-author trailers removed. The rewrite is
 * deterministic, so the same commits always map to the same GitHub commit ids.
 */
const mirror = (): void => {
  const origin = git("remote", "get-url", "origin");
  const bare = mkdtempSync(join(tmpdir(), "mirror-"));
  try {
    run("git", ["clone", "-q", "--bare", "--single-branch", "--branch", "main", origin, bare]);
    execFileSync(
      "git",
      [
        "filter-repo",
        "--force",
        "--refs",
        "main",
        "--message-callback",
        [
          "import re",
          'kept = [l for l in message.split(b"\\n") if not re.match(rb"^(Claude-Session|Amp-Thread-ID|Co-authored-by):", l, re.I)]',
          'return b"\\n".join(kept).rstrip(b"\\n") + b"\\n"',
        ].join("\n"),
      ],
      {
        cwd: bare,
        env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_SYSTEM: "/dev/null" },
      },
    );
    const left = run("git", ["log", "main", "--format=%(trailers:only,unfold)"], bare);
    if (/^(claude-session|amp-thread-id|co-authored-by):/im.test(left))
      throw new Error("the mirror still holds trailers");
    run("git", ["push", GITHUB, "main:main"], bare);
  } finally {
    rmSync(bare, { recursive: true, force: true });
  }
};

const refuse = (changes: string[], refusals: string[]): void => {
  if (changes.length > 0) jj("abandon", ...changes);
  process.stdout.write(`REFUSED\n${refusals.map((each) => `  ${each}`).join("\n")}\n`);
  process.exitCode = 1;
};

/** Whether what arrived on main could change what the batch's checks answered. */
const shares = (arrived: string[], ours: string[]): boolean => {
  const areas = new Set(ours.map((path) => AREA.exec(path)?.[1]));
  areas.delete(undefined);
  return arrived.some((path) => SHARED.test(path) || areas.has(AREA.exec(path)?.[1]));
};

/** Regenerate and check the stack on `base`; answer whether it may land. */
const check = async (base: string, changes: string[]): Promise<boolean> => {
  const tip = changes[changes.length - 1];
  const failing = (names: string[]): false => {
    report(base, tip, names);
    return false;
  };
  rmSync(logs, { recursive: true, force: true });
  mkdirSync(logs, { recursive: true });
  jj("new", tip);
  if (changed(base, commitId(tip)).some((path) => !PROSE.test(path)) && !(await generate()))
    return failing(["gen"]);
  run("cargo", ["fmt"]);
  if (!(await step({ name: "baseline", command: ["node", "tools/dupes.ts", "--baseline"] })))
    return failing(["baseline"]);
  jj("squash", "--use-destination-message", "--into", tip);

  const ids = changes.map(commitId);
  const refused = await unmodelled(base, ids, ids[ids.length - 1]);
  if (refused.length > 0) {
    refuse(changes, refused);
    return false;
  }
  const gated = commitId(tip);
  jj("new", gated);
  const failed: string[] = [];
  const paths = changed(base, gated);
  // Every reader reads its own command (`vite.config.ts`) and cargo's configuration.
  const readers = READERS.filter(({ reads }) =>
    paths.some(
      (path) => /^(vite\.config\.ts|\.cargo\/config\.toml)$/.test(path) || reads.test(path),
    ),
  );
  await Promise.all(
    [...CHECKS, ...readers.map((reader) => [reader])].map(async (chain) => {
      for (const each of chain) if (!(await step(each))) failed.push(each.name);
    }),
  );
  // The checks ran over the working copy, so a file one of them wrote is in no commit main would
  // hold.
  const written = lines(jj("diff", "--name-only", "-r", "@"));
  if (written.length > 0) {
    writeFileSync(join(logs, "written.log"), `${written.join("\n")}\n`);
    failed.push("written");
  }
  return failed.length === 0 || failing(failed);
};

/** Stack, check and land `commits`; a refusal or a red check leaves main where it was. */
const land = async (revisions: string[], changes: string[]): Promise<void> => {
  jj("git", "fetch", "--remote", "origin");
  const base = commitId("main@origin");
  // A local main origin does not hold stays ahead of the fetched one, or in conflict with it.
  if (logged('bookmarks(exact:"main")', "commit_id").join() !== base)
    return refuse([], ["main holds commits origin's main does not; push or reset it first"]);
  const commits = revisions.map((revision) => {
    const found = logged(revision, "commit_id");
    if (found.length !== 1) throw new Error(`${revision} names ${found.length} commits, not one`);
    return found[0];
  });
  const worded = commits.flatMap(messageRefusals);
  if (worded.length > 0) return refuse([], worded);

  changes.push(...stack(base, commits));
  jj("new", base);
  const broken = changes.flatMap((change, index) => {
    const [state] = logged(
      change,
      'if(conflict, "conflicts with the batch or main", if(empty, "is already on main", "ok"))',
    );
    return state === "ok" ? [] : [`${commits[index].slice(0, 12)}: it ${state}`];
  });
  if (broken.length > 0) return refuse(changes, broken);
  const tip = changes[changes.length - 1];
  let on = base;
  let checked = false;
  for (;;) {
    if (!checked && !(await check(on, changes))) return;
    const gated = commitId(tip);
    jj("bookmark", "set", "main", "-r", gated);
    try {
      jj("git", "push", "--remote", "origin", "-b", "main");
      break;
    } catch (error) {
      jj("bookmark", "set", "main", "-r", on, "--allow-backwards");
      jj("git", "fetch", "--remote", "origin");
      const moved = commitId("main@origin");
      if (moved === on) throw error;
      process.stdout.write(`main moved to ${moved.slice(0, 12)}; restacking\n`);
      jj("rebase", "-s", changes[0], "-d", moved);
      if (logged(`${changes[0]}::${tip} & conflicts()`, "commit_id").length > 0)
        return refuse(changes, ["it conflicts with what reached main while it was checked"]);
      checked = !shares(changed(on, moved), changed(moved, commitId(tip)));
      on = moved;
    }
  }
  process.stdout.write(`LANDED ${commitId(tip).slice(0, 12)}\n`);
  report(on, tip, []);
  for (const dir of existsSync(target) ? readdirSync(target) : [])
    rmSync(join(target, dir, "incremental"), { recursive: true, force: true });
  mirror();
  process.stdout.write("mirrored to GitHub\n");
};

const report = (base: string, tip: string, failed: string[]): void => {
  if (failed.length > 0) {
    process.exitCode = 1;
    process.stdout.write(
      `RED ${failed.join(" ")}; main has not moved, the stack is at ${tip}\n${failed
        .map((name) => `  ${join(logs, `${name}.log`)}`)
        .join("\n")}\n`,
    );
  }
  const spent = times.map(([name, seconds]) => `${name} ${Math.round(seconds)}s`).join(", ");
  process.stdout.write(`time: ${spent}\nlines: ${net(base, commitId(tip))}\n`);
};

const revisions = process.argv.slice(2);
const changes: string[] = [];
const started = Date.now();
try {
  if (revisions.length === 0) throw new Error("usage: node tools/land.ts <commits, oldest first>");
  turn();
  await land(revisions, changes);
} catch (error) {
  process.stderr.write(`land: ${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
} finally {
  if (changes.length > 0) jj("new", "main");
  process.stdout.write(`took ${Math.round((Date.now() - started) / 1000)}s\n`);
}
