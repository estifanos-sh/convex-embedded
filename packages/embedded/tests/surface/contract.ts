import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, relative, resolve } from "node:path";

import { describe, expect, test } from "vitest";

const repoRoot = resolve(import.meta.dirname, "../../../..");
const resolveDependency = createRequire(import.meta.url).resolve;

// Resolved rather than written out: both sit under a pnpm store path carrying a version this test
// must not pin. contract.ts fails loudly when a mutation reaches no input, so a path that goes
// stale is a red test rather than a vacuous green one.
const TYPESCRIPT_LIB_ES5 = relative(
  repoRoot,
  resolve(dirname(resolveDependency("typescript")), "lib.es5.d.ts"),
);
const CONVEX_VALIDATOR_TYPES = relative(
  repoRoot,
  resolve(
    dirname(resolveDependency("convex/package.json")),
    "dist/esm-types/values/validators.d.ts",
  ),
);

describe("generated contracts", () => {
  test("bind every local ABI to its checked semantic source surface", () => {
    expect(() =>
      execFileSync(process.execPath, ["packages/embedded/scripts/contract.ts", "--check"], {
        cwd: resolve(import.meta.dirname, "../../../.."),
        stdio: "pipe",
      }),
    ).not.toThrow();
  });

  test("lists the complete OPFS import ABI", () => {
    const surface = JSON.parse(semanticSurface("storage")) as { opfsImports: string[] };
    expect(surface.opfsImports).toEqual([
      "opfs_close_file:1",
      "opfs_get_file:2",
      "opfs_is_dedicated_worker:0",
      "opfs_read:4",
      "opfs_remove_file:2",
      "opfs_size:1",
      "opfs_sync:1",
      "opfs_truncate:2",
      "opfs_write:4",
    ]);
  });

  test("detects runtime helpers and Rust exports beyond their TypeScript declarations", () => {
    expectSurfaceDrift(
      "wire",
      "packages/embedded/src/component/merge/engine.ts",
      "const MAX_I64 = 9_223_372_036_854_775_807n;",
      "const MAX_I64 = 9_223_372_036_854_775_806n;",
    );
    expectSurfaceDrift(
      "browser",
      "packages/embedded/src/browser/coordinator/protocol.ts",
      "SeekLeader: 1",
      "SeekLeader: 101",
    );
    expectSurfaceDrift(
      "mobile",
      "crates/mobile/src/ffi.rs",
      "fn cem_bridge_contract_id",
      "fn cem_changed_bridge_contract_id",
    );
    expectSurfaceDrift(
      "mobile",
      "crates/storage/src/types/doc.rs",
      "pub struct ColumnDef {",
      "pub struct ColumnDef { pub contract_probe: Option<String>,",
    );
    expectSurfaceDrift(
      "storage",
      "crates/node/src/lib.rs",
      "const REMOTE_INGRESS_FRAMES: usize = 128;",
      "const REMOTE_INGRESS_FRAMES: usize = 129;",
    );
    expectSurfaceDrift(
      "storage",
      "crates/node/src/lib.rs",
      "fn binding_contract_id",
      "fn changed_binding_contract_id",
    );
    expectSurfaceDrift(
      "storage",
      "crates/node/src/lib.rs",
      "fn merge_materialized_read",
      "fn changed_merge_materialized_read",
    );
    expectSurfaceDrift(
      "storage",
      "packages/embedded/src/browser/opfs.ts",
      "opfs_read(handle: number, ptr: number, len: number, offset: number): number {",
      "opfs_read(handle: number, ptr: number, len: number, offset: number, flags: number): number {",
    );
  }, 20_000);

  test("normalizes implementation comments and formatting before hashing", () => {
    expectNoSurfaceDrift(
      "packages/embedded/src/component/merge/engine.ts",
      "const ACTOR_BYTES = 16;",
      "// kept out of the semantic source\nconst ACTOR_BYTES = 16;",
    );
    expectNoSurfaceDrift(
      "crates/node/src/lib.rs",
      "const REMOTE_INGRESS_FRAMES: usize = 128;",
      "// kept out of the semantic source\nconst REMOTE_INGRESS_FRAMES: usize = 128;",
    );
  }, 20_000);

  test("scope both native host adapters to what actually crosses the addon boundary", () => {
    // The napi addon imports nothing from JavaScript, so a host loader can only decide which
    // artifact to open — never make the one it opened disagree with the caller, which is the only
    // thing the ID is entitled to refuse. `src/node` and `src/bun` do the identical job against the
    // identical addon, each with its own resolver and its own client, so neither is hashed. These
    expectNoHashedInput(
      "packages/embedded/src/node/artifact.ts",
      "export function loadNativeModule",
      "export function loadNativeModuleProbe",
    );
    expectNoHashedInput(
      "packages/embedded/src/node/client.ts",
      'import { loadNativeModule } from "./artifact";',
      'import { loadNativeModule as probe } from "./artifact";',
    );
    expectNoHashedInput(
      "packages/embedded/src/bun/native.ts",
      "export function loadBunNativeModule",
      "export function loadBunNativeModuleProbe",
    );
    expectNoHashedInput(
      "packages/embedded/src/bun/client.ts",
      'import { loadBunNativeModule } from "./native";',
      'import { loadBunNativeModule as probe } from "./native";',
    );

    expectNoHashedInput(
      "packages/embedded/src/browser/coordinator/runtime.ts",
      "export interface CoordinatorRuntime",
      "export interface CoordinatorRuntimeProbe",
    );
    expectSurfaceDrift(
      "mobile",
      "crates/mobile/src/lib.rs",
      "pub(crate) fn open_path(",
      "pub(crate) fn open_path_probe(",
    );
    expectSurfaceDrift(
      "storage",
      "crates/storage/src/types/doc.rs",
      "fn decode_real<'de, D>",
      "fn decode_real_probe<'de, D>",
    );
    expectSurfaceDrift(
      "storage",
      "crates/storage/src/sql/core.rs",
      "fn quote_ident(",
      "fn quote_ident_probe(",
    );

    expectNoSurfaceDrift(
      "packages/embedded/src/browser/opfs.ts",
      "const ACCESS_HANDLE_RETRY_BASE_MS = 10;",
      "const ACCESS_HANDLE_RETRY_BASE_MS = 11;",
    );
  }, 40_000);

  test("keep the replication crate out of both native binding identities", () => {
    // `remote` compiles into the napi addon and the mobile static library alike, and neither FFI
    // carries one of its types: node converts every tick and settlement through the `Js*` structs
    // in crates/node/src/lib.rs, and mobile's `remote::StartOptions` resolves to its own
    // crates/mobile/src/remote.rs module rather than to this crate. Its compatibility boundary is
    // the hand-authored descriptor in protocol/embedded.json, so hashing it here would rebuild
    // every native artifact for a change no caller of either binding can observe.
    expectNoHashedInput(
      "crates/remote/src/driver/mod.rs",
      "pub struct RemoteDocPush {",
      "pub struct RemoteDocPush { pub contract_probe: Option<String>,",
    );
  }, 20_000);

  test("keep the TypeScript standard library out of every local ABI identity", () => {
    // `interface ArrayBuffer` is reached by all three boundaries — every one of them passes bytes.
    // Rust, Swift, and Kotlin never read lib.es5.d.ts, so editing it changes nothing that crosses a
    // boundary and must not rotate an ID, or a TypeScript upgrade forces a WASM and native rebuild.
    expectNoSurfaceDrift(
      TYPESCRIPT_LIB_ES5,
      "interface ArrayBuffer {",
      "interface ArrayBuffer { contractProbe?: never;",
    );
  }, 30_000);

  test("keep dependency types that are structurally part of a boundary", () => {
    // StoreSchema embeds convex's ValidatorJSON by structure and the Rust binding decodes exactly
    // that shape, so this is a real ABI change. Excluding node_modules wholesale would satisfy the
    // standard-library test above and go blind to this one.
    expectSurfaceDrift(
      "mobile",
      CONVEX_VALIDATOR_TYPES,
      "export type ValidatorJSON = {",
      "export type ValidatorJSON = { contractProbe?: string;",
    );
  }, 20_000);
});

function expectNoSurfaceDrift(file: string, before: string, after: string): void {
  const result = spawnSync(
    process.execPath,
    [
      "packages/embedded/scripts/contract.ts",
      "--check",
      "--test-source-mutation",
      file,
      before,
      after,
    ],
    { cwd: repoRoot, encoding: "utf8" },
  );
  expect(result.stderr).not.toContain("semantic surface changed");
  expect(result.status).toBe(0);
}

/**
 * Asserts a file reaches no hashed input at all, which {@link expectNoSurfaceDrift} cannot say: a
 * mutation that lands nowhere is exactly the failure contract.ts raises, so a "did not rotate"
 * assertion reads that raise as red. The direction that matters still cannot go stale-green —
 * putting the file back in a surface makes the mutation land and the raise disappear.
 */
function expectNoHashedInput(file: string, before: string, after: string): void {
  // Nothing reads the file, so contract.ts never checks the anchor. Check it here, or a rename
  // leaves this passing about a string the file no longer contains.
  expect(readFileSync(resolve(repoRoot, file), "utf8")).toContain(before);
  const result = spawnSync(
    process.execPath,
    [
      "packages/embedded/scripts/contract.ts",
      "--check",
      "--test-source-mutation",
      file,
      before,
      after,
    ],
    { cwd: repoRoot, encoding: "utf8" },
  );
  expect(result.stderr).toContain(`test source mutation was never applied to ${file}`);
  expect(result.status).not.toBe(0);
}

function expectSurfaceDrift(
  contract: "browser" | "mobile" | "storage" | "wire",
  file: string,
  before: string,
  after: string,
): void {
  const result = spawnSync(
    process.execPath,
    [
      "packages/embedded/scripts/contract.ts",
      "--check",
      "--test-source-mutation",
      file,
      before,
      after,
    ],
    { cwd: resolve(import.meta.dirname, "../../../.."), encoding: "utf8" },
  );
  expect(result.status).not.toBe(0);
  expect(result.stderr).toContain("Generated contract drift:");
  expect(result.stderr).toContain(contractOutput(contract));
}

function contractOutput(contract: "browser" | "mobile" | "storage" | "wire"): string {
  return {
    browser: "packages/embedded/src/browser/coordinator/contract.ts",
    mobile: "packages/embedded/src/expo/contract.ts",
    storage: "packages/embedded/src/storage/contract.ts",
    wire: "packages/embedded/src/contract/generated.ts",
  }[contract];
}

function semanticSurface(name: string): string {
  return execFileSync(
    process.execPath,
    ["packages/embedded/scripts/contract.ts", "--print-surface", name],
    { cwd: repoRoot, encoding: "utf8" },
  );
}
