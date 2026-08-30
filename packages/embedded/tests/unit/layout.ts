/**
 * `law:layout`, written from the sentence in `AGENTS.md` rather than from the tree it describes.
 *
 * @remarks
 * The law is a statement about where things sit, so every check here is static: it reads the law's
 * own prose for the paths it names, then walks the repository, the lane configurations, and the
 * root `vite.config.ts` and compares the arrangement against the sentence. Placement is exactly the
 * kind of claim a green suite cannot notice going stale — a harness module moves, a lane grows an
 * inline option reader, and nothing anywhere fails.
 *
 * `scripts/style.ts` already audits the *names* files carry (one lowercase word, no `index`, the
 * entrypoint bijection, the face-pair rule under `src/`). Nothing there audits placement, which is
 * what this law is about.
 *
 * @internal
 */
import { execFileSync } from "node:child_process";
import type { Dirent } from "node:fs";
import { readdirSync, readFileSync } from "node:fs";
import { basename, extname, join, relative, resolve } from "node:path";

import { describe, expect, test } from "vitest";

const repoRoot = resolve(import.meta.dirname, "..", "..", "..", "..");
const packageDir = join(repoRoot, "packages", "embedded");

function readRepoFile(relativePath: string): string {
  return readFileSync(join(repoRoot, relativePath), "utf8");
}

const agents = readRepoFile("AGENTS.md");

/** The prose one `law:<id>` anchor closes, back to the anchor before it. */
function lawText(id: string): string {
  const anchor = `<!-- law:${id} -->`;
  const end = agents.indexOf(anchor);
  if (end < 0) throw new Error(`AGENTS.md carries no ${anchor}.`);
  const previous = agents.lastIndexOf("-->", end - 1);
  return agents.slice(previous < 0 ? 0 : previous + 3, end);
}

const law = lawText("layout");

/** The directory paths a passage names in backticks, in the order it names them. */
function backtickedDirectories(passage: string): string[] {
  return [...passage.matchAll(/`([^`\s]+\/)`/g)].map((match) => match[1] as string);
}

// The law's first sentence places generated output; everything after "Root tool config" places
// authored code. Splitting there keeps both lists in the document's own words.
const divide = law.indexOf("Root tool config");
if (divide < 0) throw new Error("law:layout no longer names the root tool config.");

const placementSentence = law.slice(divide);
const scratchDirectories = backtickedDirectories(law.slice(0, divide));
const placedDirectories = backtickedDirectories(placementSentence);
const rootConfigFiles = [...placementSentence.matchAll(/`([^`\s/]+\.(?:json|toml))`/g)].map(
  (match) => match[1] as string,
);

const harnessDirectories = placedDirectories.filter((path) => path.endsWith("harness/"));
const testkitDirectory = placedDirectories.find((path) => path.endsWith("testkit/")) ?? "";
const viteDirectory = placedDirectories.find((path) => path.endsWith("vite/")) ?? "";

// ---------------------------------------------------------------------------
// Walking the repository.
// ---------------------------------------------------------------------------

const opaqueDirectories = new Set(["node_modules", "vendor", "_generated", "__screenshots__"]);

/**
 * A tree that is not this repository's authored source.
 *
 * @remarks
 * Dot-directories are skipped wholesale because `.claude/worktrees` holds linked clones of this
 * repository: descending would report every path below twice, once per clone.
 */
function isOpaque(entry: Dirent): boolean {
  return entry.isDirectory() && (opaqueDirectories.has(entry.name) || entry.name.startsWith("."));
}

/** Walk `root`, visiting every entry; a directory is descended only when `visit` returns true. */
function walk(root: string, visit: (path: string, entry: Dirent) => boolean): void {
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    const path = join(root, entry.name);
    if (visit(path, entry) && entry.isDirectory()) walk(path, visit);
  }
}

/** Every authored TypeScript module under `root`. */
function authoredModules(root: string): string[] {
  const found: string[] = [];
  walk(root, (path, entry) => {
    if (isOpaque(entry)) return false;
    if (!entry.isDirectory() && entry.name.endsWith(".ts")) found.push(relative(repoRoot, path));
    return true;
  });
  return found;
}

const scratchNames = new Set(
  scratchDirectories.map((path) => path.replace(/\/$/, "").split("/").pop() as string),
);

/** Every directory in the tree carrying one of the names the law reserves for generated output. */
const scratchPaths: string[] = [];
walk(repoRoot, (path, entry) => {
  if (!entry.isDirectory()) return false;
  if (scratchNames.has(entry.name)) {
    scratchPaths.push(relative(repoRoot, path));
    return false;
  }
  return !isOpaque(entry);
});
scratchPaths.sort();

function git(args: readonly string[]): string[] {
  try {
    return execFileSync("git", [...args], { cwd: repoRoot, encoding: "utf8" })
      .split("\n")
      .filter(Boolean);
  } catch {
    return [];
  }
}

const ignoredScratchPaths = new Set(git(["check-ignore", "--", ...scratchPaths]));

// ---------------------------------------------------------------------------
// The inventories the checks below read.
// ---------------------------------------------------------------------------

const testModules = authoredModules(join(packageDir, "tests"));
const laneModules = authoredModules(join(packageDir, "vite"));
const toolModules = [
  ...testModules,
  ...laneModules,
  ...authoredModules(join(packageDir, "scripts")),
  ...authoredModules(join(repoRoot, "config")),
  ...authoredModules(join(repoRoot, "scripts")),
];

/** Every path under `tests/` whose stem is `harness`, directories marked with a trailing slash. */
const harnessPaths: string[] = [];
walk(join(packageDir, "tests"), (path, entry) => {
  if (isOpaque(entry)) return false;
  const stem = entry.isDirectory() ? entry.name : basename(entry.name, extname(entry.name));
  if (stem === "harness") {
    harnessPaths.push(relative(repoRoot, path) + (entry.isDirectory() ? "/" : ""));
  }
  return entry.isDirectory();
});
harnessPaths.sort();

/**
 * Every module that resolves a benchmark knob out of the process environment.
 *
 * @remarks
 * Both spellings the repository uses: a direct `process.env` read, and an `EMBEDDED_*` name handed
 * to one of the `config/read.ts` readers. Neither pattern matches its own source here — the regex
 * escapes the dots and the reader form needs a literal `(` — so this module is not its own finding.
 */
const benchOptionRead = /process\.env\.EMBEDDED_[A-Z0-9_]+|read[A-Za-z]*\(\s*"EMBEDDED_[A-Z0-9_]+/;
const optionReaders = toolModules.filter((file) => benchOptionRead.test(readRepoFile(file)));

const setupModules = laneModules.flatMap((file) =>
  [...readRepoFile(file).matchAll(/\b(?:globalSetup|setupFiles):\s*\[([^\]]*)\]/g)].flatMap(
    (block) =>
      [...(block[1] as string).matchAll(/"([^"]+)"/g)].map((quoted) =>
        join("packages", "embedded", quoted[1] as string),
      ),
  ),
);

// Construction rather than mention: a prose reference to the class — this module's own, and the
// registry's — is not a second scripted server.
const socketServers = testModules.filter((file) =>
  /new WebSocketServer\(/.test(readRepoFile(file)),
);

/** Every file the repository's `.ts` tree carries under one of the names the law puts at the root. */
const rootConfigCopies = new Map(rootConfigFiles.map((name) => [name, [] as string[]]));
walk(repoRoot, (path, entry) => {
  if (isOpaque(entry) || scratchNames.has(entry.name)) return false;
  rootConfigCopies.get(entry.name)?.push(relative(repoRoot, path));
  return true;
});

// ---------------------------------------------------------------------------
// Resolving a `projects: [...]` array to the modules it assembles.
// ---------------------------------------------------------------------------

const assemblies = [
  "vite.config.ts",
  join("packages", "embedded", "vite.config.ts"),
  ...laneModules,
].filter((file) => /\bprojects:\s*\[/.test(readRepoFile(file)));

/** The module each identifier in a config's `projects` array is defined in. */
function projectSources(file: string): string[] {
  const text = readRepoFile(file);
  const list = /\bprojects:\s*\[([^\]]*)\]/.exec(text);
  if (list === null) return [];
  return [...(list[1] as string).matchAll(/\w+/g)].map((match) => {
    const specifier = new RegExp(
      String.raw`import\s*\{[^}]*\b${match[0]}\b[^}]*\}\s*from\s*"([^"]+)"`,
    ).exec(text);
    // An identifier with no import is declared in the config itself.
    if (specifier === null) return file;
    return relative(
      repoRoot,
      resolve(repoRoot, join(file, ".."), (specifier[1] as string).replace(/\.js$/, ".ts")),
    );
  });
}

const projectModules = assemblies.flatMap((file) => projectSources(file));

const declaredProjects = toolModules.filter((file) =>
  /\bexport const \w*Project\b/.test(readRepoFile(file)),
);

/**
 * The top-level statements of a module.
 *
 * @remarks
 * A depth counter over brackets rather than a parser: it is exact for a config whose only literals
 * are balanced, which is what "imports plus one assembly" means, and it reports the statement text
 * so a failure names what else the file holds.
 */
function topLevelStatements(source: string): string[] {
  const text = source.replaceAll(/\/\*[\s\S]*?\*\//g, "").replaceAll(/^[ \t]*\/\/.*$/gm, "");
  const statements: string[] = [];
  let depth = 0;
  let current = "";
  for (const char of text) {
    if (depth === 0 && current === "" && /\s/.test(char)) continue;
    current += char;
    if ("([{".includes(char)) depth += 1;
    else if (")]}".includes(char)) depth -= 1;
    else if (char === ";" && depth === 0) {
      statements.push(current.trim());
      current = "";
    }
  }
  if (current.trim() !== "") statements.push(current.trim());
  return statements;
}

describe("the layout inventory these checks read", () => {
  // Every check below concludes from a list, and a parser that quietly found nothing would satisfy
  // all of them at once. What was read is asserted before anything is concluded from it.
  test("names the paths law:layout gives, over a live git index", () => {
    expect(scratchDirectories).toEqual(["dist/", "target/", "packages/embedded/tests/bench/.out/"]);
    expect(placedDirectories).toEqual([
      "packages/embedded/tests/browser/harness/",
      "packages/embedded/tests/bench/harness/",
      "packages/embedded/tests/testkit/",
      "packages/embedded/vite/",
    ]);
    expect(rootConfigFiles).toEqual([".fallowrc.json", "rust-toolchain.toml"]);
    expect(git(["ls-files", "--", "AGENTS.md"])).toEqual(["AGENTS.md"]);
    expect(scratchPaths.length).toBeGreaterThan(0);
    expect(harnessPaths).toEqual(expect.arrayContaining(harnessDirectories));
    expect(optionReaders.length).toBeGreaterThan(0);
    expect(setupModules.length).toBeGreaterThan(0);
    expect(socketServers).toHaveLength(1);
    expect(projectModules.length).toBeGreaterThan(0);
  });
});

describe("generated and scratch paths", () => {
  test("law:layout — every generated and scratch path is outside source control", () => {
    expect(scratchPaths.filter((path) => !ignoredScratchPaths.has(path))).toEqual([]);
  });

  test("law:layout — no generated or scratch path holds a tracked file", () => {
    expect(git(["ls-files", "--", ...scratchPaths])).toEqual([]);
  });

  test("law:layout — every bench artifact lands under `tests/bench/.out/`", async () => {
    const paths = (await import("../bench/harness/paths")) as Record<string, unknown>;
    const artifacts = Object.entries(paths).filter(([name]) => name.endsWith("OutPath"));
    const out = join(repoRoot, scratchDirectories[2] as string);
    expect(
      artifacts.filter(([, path]) => !String(path).startsWith(out)).map(([name]) => name),
    ).toEqual([]);
  });
});

describe("root tool config", () => {
  test("law:layout — each root tool config is one file, and it is at the root", () => {
    expect([...rootConfigCopies.values()]).toEqual(rootConfigFiles.map((name) => [name]));
  });
});

describe("test harness code", () => {
  test("law:layout — harness code lives in a harness directory the law names", () => {
    expect(harnessPaths.filter((path) => !harnessDirectories.includes(path))).toEqual([]);
  });

  // `test.fails` because the bench option readers are spread across four places outside the two
  // harness directories. `config/bench.ts` is the worst of them: it calls itself "the single source
  // of every benchmark default" and resolves 26 `EMBEDDED_*` knobs from the repository root, which
  // is neither harness directory. The lane definitions `vite/browser.ts` and `vite/metal.ts` read
  // their own knobs inline instead of taking them from `browserBench`/`metalBench`, and the bench
  // entrypoints `tests/bench/{scale,compaction,causal}.ts` read theirs beside the harness that
  // already owns option reading.
  test.fails("law:layout — a module that reads a benchmark option is harness code", () => {
    expect(
      optionReaders.filter((file) => !harnessDirectories.some((dir) => file.startsWith(dir))),
    ).toEqual([]);
  });
});

describe("runner-facing setup", () => {
  test("law:layout — every lane's globalSetup and setupFiles module lives in `tests/testkit/`", () => {
    expect(setupModules.filter((file) => !file.startsWith(testkitDirectory))).toEqual([]);
  });

  test("law:layout — the scripted socket server lives in `tests/testkit/`", () => {
    expect(socketServers.filter((file) => !file.startsWith(testkitDirectory))).toEqual([]);
  });
});

describe("vitest project definitions", () => {
  test("law:layout — every project a config assembles is defined under `packages/embedded/vite/`", () => {
    expect(projectModules.filter((file) => !file.startsWith(viteDirectory))).toEqual([]);
  });

  test("law:layout — nothing outside `packages/embedded/vite/` declares a project", () => {
    expect(declaredProjects.filter((file) => !file.startsWith(viteDirectory))).toEqual([]);
  });

  // The demo application's `demos/browser/vite/vite.config.ts` is a Vite build config that declares
  // no vitest project, so the sentence's "so" — the projects live under `vite/`, therefore this
  // file is only assembly — does not reach it.
  test("law:layout — `vite.config.ts` is imports and one `defineConfig` assembly", () => {
    expect(
      topLevelStatements(readRepoFile("vite.config.ts")).filter(
        (statement) => !statement.startsWith("import "),
      ),
    ).toEqual([expect.stringMatching(/^export default defineConfig\(/)]);
  });
});
