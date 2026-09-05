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

  test("detects runtime helpers and Rust exports beyond their TypeScript declarations", () => {
    expectSurfaceDrift(
      "browser",
      "packages/embedded/src/browser/coordinator/protocol.ts",
      "function isCanonicalFence",
      "function isChangedCanonicalFence",
    );
    expectSurfaceDrift(
      "browser",
      "packages/embedded/src/browser/identity.ts",
      "function runtimeScope",
      "function changedRuntimeScope",
    );
    expectSurfaceDrift(
      "mobile",
      "crates/mobile/src/ffi.rs",
      "fn cem_bridge_contract_id",
      "fn cem_changed_bridge_contract_id",
    );
    expectSurfaceDrift(
      "storage",
      "crates/node/src/lib.rs",
      "fn binding_contract_id",
      "fn changed_binding_contract_id",
    );
    expectSurfaceDrift(
      "storage",
      "packages/embedded/src/browser/opfs.ts",
      "export class OpfsDirectory",
      "export class ChangedOpfsDirectory",
    );
  }, 20_000);

  test("scope both native host adapters to what actually crosses the addon boundary", () => {
    // The napi addon imports nothing from JavaScript, so a host loader can only decide which
    // artifact to open — never make the one it opened disagree with the caller, which is the only
    // thing the ID is entitled to refuse. `src/node` and `src/bun` do the identical job against the
    // identical addon, each with its own resolver and its own client, so neither is hashed. These
    // pin that symmetry: re-adding either directory to `implementationSources` makes the mutation
    // land and turns the matching case red.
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

    // The browser loader is the contrast that makes the rule a rule rather than a preference: it
    // builds the wasm import object the module links against and negotiates the shared memory the
    // artifact declares, so an edit here really can leave a valid artifact uninstantiable.
    expectSurfaceDrift(
      "storage",
      "packages/embedded/src/browser/artifact.ts",
      "function instantiateStorageModule(",
      "function instantiateStorageModuleProbe(",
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
      "crates/remote/src/driver.rs",
      "pub struct RemoteDocPush {",
      "pub struct RemoteDocPush { pub contract_probe: Option<String>,",
    );
  }, 20_000);

  test("bind the mobile bridge to the storage domain types it decodes into", () => {
    // The bridge deserializes the wire payload straight into these and serializes its responses
    // back out of them, so a renamed field or a changed serde spelling is a native ABI break that
    // no file under crates/mobile records. One probe per listed file: dropping any one of them
    // from the surface makes an edit to it invisible to the mobile ID, which is the failure this
    // guard exists to make loud.
    const anchors = {
      "doc.rs": "pub struct StoreSchema {",
      "migration.rs": "pub struct MigrationCandidate {",
      "mutation.rs": "pub struct CommitOptions {",
      "remote.rs": "pub struct RemotePageWrite {",
      "schedule.rs": "pub struct ScheduledJob {",
      "upload.rs": "pub struct PendingUpload {",
    };
    for (const [file, anchor] of Object.entries(anchors)) {
      expectSurfaceDrift(
        "mobile",
        `crates/storage/src/types/${file}`,
        anchor,
        `${anchor} pub contract_probe: Option<String>,`,
      );
    }
  }, 30_000);

  test("identify each local ABI by content alone, never by where its files sit", () => {
    for (const name of ["browser", "mobile", "storage"]) {
      const surface = semanticSurface(name);

      expect(surface.implementation.every((entry) => typeof entry === "string")).toBe(true);
      for (const declaration of surface.declarations) {
        expect(Object.keys(declaration).sort()).toEqual(["kind", "text"]);
      }

      // Order is hashed as much as content is, so it must also be derived from content: sorting
      // these by path would survive the shape checks above and still rotate the ID on a rename.
      expect([...surface.implementation].sort(compareStrings)).toEqual(surface.implementation);
      const keys = surface.declarations.map(({ kind, text }) => `${kind}:${text}`);
      expect([...keys].sort(compareStrings)).toEqual(keys);
    }
  }, 30_000);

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

interface SemanticSurface {
  declarations: Array<{ kind: string; text: string }>;
  implementation: string[];
}

function compareStrings(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

function semanticSurface(name: string): SemanticSurface {
  const printed = execFileSync(
    process.execPath,
    ["packages/embedded/scripts/contract.ts", "--print-surface", name],
    {
      cwd: resolve(import.meta.dirname, "../../../.."),
      encoding: "utf8",
      maxBuffer: 64 * 1024 * 1024,
    },
  );
  return JSON.parse(printed) as SemanticSurface;
}

function expectSurfaceDrift(contract: string, file: string, before: string, after: string): void {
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
  expect(result.stderr).toContain(`protocol/${contract}.json semantic surface changed`);
}
