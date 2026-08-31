import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { laneTestCounts } from "../../tests/testkit/lanes.ts";

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const target = bunNativeTarget();
const addon = resolve(packageDir, "dist/native", target, "convex-embedded.node");

// This lane's preconditions are environmental, so they are checked before any test rather than
// letting a missing Bun or a missing addon shrink the run into a green skip.
requireBun();
if (!existsSync(addon)) {
  throw new Error(
    `The Bun lane needs a native artifact at ${addon}. Run \`vp run @estifanos-sh/convex-embedded#native\` first.`,
  );
}

runSuite();
runCompiledBinary();
console.log("Bun lane passed.");

function requireBun(): void {
  try {
    execFileSync("bun", ["--version"], { stdio: "pipe" });
  } catch {
    throw new Error("The Bun lane needs `bun` on PATH. Install it from https://bun.sh.");
  }
}

function runSuite(): void {
  // `bun test` writes its report to stderr, so both streams are read rather than assumed.
  const run = spawnSync("bun", ["test", "./tests/bun/client.ts"], {
    cwd: packageDir,
    encoding: "utf8",
  });
  const output = `${run.stdout}${run.stderr}`;
  const passed = Number(/^\s*(\d+) pass$/m.exec(output)?.[1] ?? "0");
  const failed = Number(/^\s*(\d+) fail$/m.exec(output)?.[1] ?? "0");
  process.stdout.write(output);
  if (run.status !== 0) throw new Error("The Bun lane exited non-zero.");
  if (failed > 0) throw new Error(`The Bun lane reported ${failed} failing tests.`);
  if (passed < laneTestCounts.bun) {
    throw new Error(
      `The Bun lane executed ${passed} tests but holds ${laneTestCounts.bun}. A filter, a skip, or a dropped file shrank the run.`,
    );
  }
}

/**
 * `bun build --compile` embeds a `.node` addon only when some module in the bundled graph names it
 * with a literal `require` specifier, and a resolver that searches candidate paths at runtime
 * cannot be embedded at all. The binary below is run from a directory that contains nothing else,
 * which is the only way to tell an embedded addon from one that was merely found again on disk.
 */
function runCompiledBinary(): void {
  const workspace = mkdtempSync(join(tmpdir(), "convex-embedded-bun-compile-"));
  try {
    const binary = join(workspace, "convex-embedded");
    // Built from the throwaway workspace, not the package: `bun build --compile` drops an
    // intermediate `.<hash>.bun-build` in its working directory, and the checkout is not a scratch
    // path. Bun resolves the entry's own relative specifiers against the entry file either way.
    execFileSync(
      "bun",
      ["build", "--compile", resolve(packageDir, "tests/bun/cli.ts"), "--outfile", binary],
      { cwd: workspace, stdio: "inherit" },
    );
    // Deliberately minimal: no CONVEX_EMBEDDED_NATIVE, and nothing pointing back at the checkout.
    const environment: NodeJS.ProcessEnv = {
      CONVEX_EMBEDDED_DB: join(workspace, "db.sqlite3"),
      NODE_ENV: process.env.NODE_ENV,
      PATH: "/usr/bin:/bin",
    };
    execFileSync(binary, ["send", "compiled"], { cwd: workspace, env: environment, stdio: "pipe" });
    const listed = execFileSync(binary, ["list"], {
      cwd: workspace,
      encoding: "utf8",
      env: environment,
      stdio: ["ignore", "pipe", "pipe"],
    });
    if (listed.trim() !== "compiled") {
      throw new Error(`The compiled Bun binary listed ${JSON.stringify(listed)}.`);
    }
    const megabytes = (statSync(binary).size / 1024 / 1024).toFixed(1);
    console.log(`Compiled single-file binary: ${megabytes} MB, ran with no addon on disk.`);
  } finally {
    rmSync(workspace, { force: true, recursive: true });
  }
}

function bunNativeTarget(): string {
  if (process.platform === "linux") return `linux-${process.arch}-gnu`;
  return `${process.platform}-${process.arch}`;
}
