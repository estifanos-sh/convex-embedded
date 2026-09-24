import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { resolve } from "node:path";

import { environmentValue, workspaceRoot } from "./workspace.ts";

export function cargoTargetDir(): string {
  const configured = environmentValue("CARGO_TARGET_DIR");
  if (configured) return resolve(workspaceRoot, configured);
  const workspace = createHash("sha256").update(workspaceRoot).digest("hex").slice(0, 16);
  return resolve(tmpdir(), "embedded-target", workspace);
}

export function skipWasmOpt(): boolean {
  return environmentValue("CONVEX_EMBEDDED_SKIP_WASM_OPT") === "1";
}

export function nativeTarget(): string {
  const arch = process.arch;
  if (process.platform === "darwin") return `darwin-${arch}`;
  if (process.platform === "win32") return `win32-${arch}`;
  if (process.platform === "linux") return `linux-${arch}-${hasGlibc() ? "gnu" : "musl"}`;
  return `${process.platform}-${arch}`;
}

function hasGlibc(): boolean {
  const report = process.report?.getReport() as
    | { header?: { glibcVersionRuntime?: string } }
    | undefined;
  return Boolean(report?.header?.glibcVersionRuntime);
}
