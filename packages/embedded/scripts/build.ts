import { spawnSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { workspaceVp } from "../../../config/workspace.ts";

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");

run(process.execPath, ["scripts/contract.ts", "--check"], packageDir);
run(workspaceVp(), ["pack"], packageDir);
await import("./wasm.ts");
await import("./native.ts");
run(process.execPath, ["scripts/mobile.ts", "ios"], packageDir);
run(process.execPath, ["scripts/mobile.ts", "android"], packageDir);

function run(command: string, args: string[], cwd: string, env = process.env): void {
  const result = spawnSync(command, args, { cwd, env, stdio: "inherit" });
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
}
