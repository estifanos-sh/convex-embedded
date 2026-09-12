import { tmpdir } from "node:os";
import { resolve } from "node:path";

import { environmentValue, workspaceRoot } from "./workspace.ts";

export function cargoTargetDir(): string {
  const configured = environmentValue("CARGO_TARGET_DIR");
  return configured ? resolve(workspaceRoot, configured) : resolve(tmpdir(), "embedded-target");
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
