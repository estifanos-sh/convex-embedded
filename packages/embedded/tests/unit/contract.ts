import { execFileSync, spawnSync } from "node:child_process";
import { resolve } from "node:path";

import { describe, expect, test } from "vite-plus/test";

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
});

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
