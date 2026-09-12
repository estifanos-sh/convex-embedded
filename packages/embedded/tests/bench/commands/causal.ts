import { spawnSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { workspaceVp } from "../../../../../config/workspace.ts";
import { benchValue } from "./args.ts";

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const args = process.argv.slice(2);
const env = { ...process.env, EMBEDDED_BENCH_CAUSAL: "1" };
const flags: Array<[string, string]> = [
  ["--depths", "EMBEDDED_CAUSAL_BENCH_DEPTHS"],
  ["--budget-ms", "EMBEDDED_CAUSAL_BENCH_BUDGET_MS"],
  ["--hard-limit-ms", "EMBEDDED_CAUSAL_BENCH_HARD_LIMIT_MS"],
  ["--operations", "EMBEDDED_CAUSAL_BENCH_OPERATIONS"],
  ["--out", "EMBEDDED_CAUSAL_BENCH_OUT"],
  ["--rounds", "EMBEDDED_CAUSAL_BENCH_ROUNDS"],
  ["--seed-batch", "EMBEDDED_CAUSAL_BENCH_SEED_BATCH"],
  ["--target-ms", "EMBEDDED_CAUSAL_BENCH_TARGET_MS"],
  ["--timeout-ms", "EMBEDDED_CAUSAL_BENCH_TIMEOUT_MS"],
  ["--writers", "EMBEDDED_CAUSAL_BENCH_WRITERS"],
];
for (const [flag, name] of flags) {
  const value = benchValue(args, flag);
  if (value !== undefined) (env as Record<string, string>)[name] = value;
}

const result = spawnSync(
  workspaceVp(),
  [
    "test",
    "run",
    "--config",
    "tests/vite.config.ts",
    "--project",
    "causal",
    "--disableConsoleIntercept",
    "tests/bench/causal.ts",
  ],
  { cwd: packageDir, env, stdio: "inherit" },
);
process.exit(result.status ?? 1);
