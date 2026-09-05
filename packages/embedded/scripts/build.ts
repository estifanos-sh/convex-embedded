import { spawnSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { workspaceVp } from "../../../config/build.ts";

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");

run(process.execPath, ["scripts/contract.ts", "--check"], packageDir);
await import("./compactor.ts");
run(workspaceVp(), ["pack"], packageDir);
await import("./wasm.ts");
await import("./native.ts");
await import("./mobile.ts");

function run(command: string, args: string[], cwd: string, env = process.env): void {
  const result = spawnSync(command, args, { cwd, env, stdio: "inherit" });
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
}
