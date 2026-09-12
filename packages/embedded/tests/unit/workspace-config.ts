import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { afterEach, describe, expect, test, vi } from "vitest";

import { androidAbis, mobileSlices } from "../../../../config/mobile.js";
import { cargoTargetDir, skipWasmOpt } from "../../../../config/native.js";
import { environmentValue, workspaceRoot, workspaceVp } from "../../../../config/workspace.js";

afterEach(() => {
  vi.unstubAllEnvs();
});

describe("workspace configuration", () => {
  test("process values override the repository environment", () => {
    const root = mkdtempSync(join(tmpdir(), "embedded-environment-"));
    const file = join(root, ".env.local");
    writeFileSync(file, "VALUE=file\nFILE_ONLY=present\n");
    try {
      expect(environmentValue("VALUE", file, { VALUE: " trimmed " })).toBe("trimmed");
      expect(environmentValue("VALUE", file, { VALUE: " " })).toBe("file");
      expect(environmentValue("FILE_ONLY", file, {})).toBe("present");
    } finally {
      rmSync(root, { force: true, recursive: true });
    }
  });

  test("native paths and flags use current process overrides", () => {
    vi.stubEnv("CARGO_TARGET_DIR", "build/native");
    vi.stubEnv("CONVEX_EMBEDDED_SKIP_WASM_OPT", "1");
    vi.stubEnv("CONVEX_EMBEDDED_VP", "/tooling/vp");

    expect(cargoTargetDir()).toBe(resolve(workspaceRoot, "build/native"));
    expect(skipWasmOpt()).toBe(true);
    expect(workspaceVp()).toBe("/tooling/vp");
  });

  test("mobile slice selection preserves canonical order and rejects repeats or unknowns", () => {
    vi.stubEnv("CONVEX_EMBEDDED_MOBILE_SLICES", "x86_64,arm64-v8a");
    expect(mobileSlices(androidAbis)).toEqual(["arm64-v8a", "x86_64"]);

    vi.stubEnv("CONVEX_EMBEDDED_MOBILE_SLICES", "arm64-v8a,arm64-v8a");
    expect(() => mobileSlices(androidAbis)).toThrow(/distinct slices/);

    vi.stubEnv("CONVEX_EMBEDDED_MOBILE_SLICES", "mips");
    expect(() => mobileSlices(androidAbis)).toThrow(/received mips/);
  });
});
