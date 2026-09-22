import { spawnSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { workspaceVp } from "../../../../../config/workspace.ts";
import { benchEnv, usesNativeLayers } from "./args.ts";

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const repoRoot = resolve(packageDir, "../..");
const args = process.argv.slice(2);
const env = benchEnv(args);
const nodeConfig = ["--config", "tests/config/bench.ts", "--project", "bench"];

if (usesNativeLayers(args)) {
  run(["run", "@estifanos-sh/convex-embedded#native"], repoRoot);
}

const out = env.EMBEDDED_BENCH_OUT;
run(
  [
    "test",
    "bench",
    ...nodeConfig,
    "--disableConsoleIntercept",
    ...(out ? ["--outputJson", resolve(packageDir, out)] : []),
  ],
  packageDir,
);
if (out) env.EMBEDDED_BENCH_OUT = out.replace(/(\.json)?$/, ".cold.json");
run(
  ["test", "run", ...nodeConfig, "--disableConsoleIntercept", "tests/bench/runtime.ts"],
  packageDir,
);

function run(args: string[], cwd: string): void {
  const result = spawnSync(workspaceVp(), args, { cwd, env, stdio: "inherit" });
  if (result.status !== 0) process.exit(result.status ?? 1);
}
