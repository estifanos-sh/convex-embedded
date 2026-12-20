// The duplication gate (AGENTS.md, Reuse, never copy): fallow scans the TypeScript and jscpd the
// Rust, Swift and Kotlin, each by its own scope (`.fallowrc.json` duplicates, `.jscpd.json`). Each
// baseline in `tools/dupes` holds exactly today's clones, so a change that adds, removes or
// reshapes one re-saves them with `--baseline`, and the clones show in its diff; `lines.json`
// holds the duplicated lines of each scan, which may never exceed `main`'s. A consolidation
// leaves smaller remnants whose fingerprints are new, so the shrink is judged on lines.
import { execFile, execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const FALLOW = "tools/dupes/fallow.json";
const JSCPD = "tools/dupes/jscpd.json";
const LINES = "tools/dupes/lines.json";

interface Lines {
  typescript: number;
  native: number;
}

process.chdir(new URL("..", import.meta.url).pathname);
const saving = process.argv.includes("--baseline");

const run = (command: string, args: string[]): Promise<{ code: number; out: string }> =>
  new Promise((done) => {
    execFile(
      `node_modules/.bin/${command}`,
      args,
      { encoding: "utf8", maxBuffer: 1 << 28 },
      (error, out) =>
        done({ code: error === null ? 0 : typeof error.code === "number" ? error.code : 1, out }),
    );
  });

const field = (value: unknown, ...path: string[]): unknown =>
  path.reduce<unknown>(
    (at, key) => (typeof at === "object" && at !== null ? Reflect.get(at, key) : undefined),
    value,
  );

const count = (value: unknown): number => (typeof value === "number" ? value : 0);

const decode = (source: string | undefined): Lines | undefined => {
  if (source === undefined) return undefined;
  const parsed: unknown = JSON.parse(source);
  return {
    typescript: count(field(parsed, "typescript")),
    native: count(field(parsed, "native")),
  };
};

const main = (): string | undefined => {
  try {
    return execFileSync("git", ["show", `main:${LINES}`], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    });
  } catch {
    return undefined;
  }
};

const scratch = mkdtempSync(join(tmpdir(), "dupes-"));
const saved = join(scratch, "jscpd.json");
copyFileSync(JSCPD, saved);
const [fallow, gated] = await Promise.all([
  run("fallow", ["dupes", "-q", "--format", "json", "--no-fragments"]),
  saving
    ? run("fallow", ["dupes", "-q", "--save-baseline", FALLOW])
    : run("fallow", [
        "dupes",
        "-q",
        "--baseline",
        FALLOW,
        "--fail-on-issues",
        "--fail-on-stale-baseline",
      ]),
  run("jscpd", ["-s", "-r", "json", "-o", scratch, "--baseline", saved, "--update-baseline"]),
]);
const lines: Lines = {
  typescript: count(field(JSON.parse(fallow.out), "stats", "duplicated_lines")),
  native: count(
    field(
      JSON.parse(readFileSync(join(scratch, "jscpd-report.json"), "utf8")),
      "statistics",
      "total",
      "duplicatedLines",
    ),
  ),
};
const found: string[] = [];
if (saving) {
  copyFileSync(saved, JSCPD);
  writeFileSync(FALLOW, `${readFileSync(FALLOW, "utf8").trimEnd()}\n`);
  writeFileSync(LINES, `${JSON.stringify(lines, null, 2)}\n`);
} else {
  if (gated.code !== 0) {
    process.stderr.write(gated.out);
    found.push(
      `${FALLOW} does not hold today's TypeScript clones (the lines above); reuse the existing code, or re-save after a consolidation`,
    );
  }
  if (readFileSync(saved, "utf8") !== readFileSync(JSCPD, "utf8")) {
    found.push(
      `${JSCPD} does not hold today's Rust, Swift and Kotlin clones (\`jscpd\` lists them)`,
    );
  }
  const recorded = decode(readFileSync(LINES, "utf8"));
  if (recorded?.typescript !== lines.typescript || recorded.native !== lines.native) {
    found.push(
      `${LINES} holds ${JSON.stringify(recorded)}, the scans find ${JSON.stringify(lines)} duplicated lines`,
    );
  }
}
const base = decode(main());
for (const scan of ["typescript", "native"] as const) {
  if (base !== undefined && lines[scan] > base[scan]) {
    found.push(
      `${lines[scan]} duplicated ${scan} lines, main holds ${base[scan]}: a change may only shrink them; reuse or extend the existing code instead of copying it`,
    );
  }
}
rmSync(scratch, { recursive: true, force: true });
if (found.length > 0) {
  process.stderr.write(
    `${found.join("\n")}\nA consolidation re-saves them: \`node tools/dupes.ts --baseline\`.\n`,
  );
  process.exitCode = 1;
}
