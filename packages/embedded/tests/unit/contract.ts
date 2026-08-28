import { execFileSync, spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import { dirname, relative, resolve } from "node:path";

import { describe, expect, test } from "vitest";

const repoRoot = resolve(import.meta.dirname, "../../../..");
const resolveDependency = createRequire(import.meta.url).resolve;

// Resolved rather than written out: both sit under a pnpm store path carrying a version this test
// must not pin. contract.ts fails loudly when a mutation reaches no input, so a path that goes
// stale is a red test rather than a vacuous green one.
// `typescript6`, not `typescript`: the repository compiles with TypeScript 7, but the declaration
// closure is printed by TypeScript 6 because 7 ships no classic compiler API. Mutating 7's library
// would perturb a file the printer never opens, which contract.ts reports as a mutation that was
// never applied rather than passing vacuously.
const TYPESCRIPT_LIB_ES5 = relative(
  repoRoot,
  resolve(dirname(resolveDependency("typescript6")), "lib.es5.d.ts"),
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
