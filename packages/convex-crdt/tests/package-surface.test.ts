import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import * as publicRoot from "../src/index.js";

const packageJson = JSON.parse(
  readFileSync(new URL("../package.json", import.meta.url), "utf8"),
) as {
  exports: Record<string, unknown>;
  files: string[];
};

describe("published package surface", () => {
  it("has no runtime exports before the production engine is accepted", () => {
    expect(Object.keys(publicRoot)).toEqual([]);
  });

  it("publishes identity declarations without test-only build entries", () => {
    expect(Object.keys(packageJson.exports).sort()).toEqual([".", "./package.json"]);
    expect(packageJson.files).toEqual([
      "dist/index.mjs",
      "dist/index.d.mts",
      "dist/identity-types-*.d.mts",
      "README.md",
    ]);
    expect(packageJson.files.every((file) => !file.includes("test/"))).toBe(true);
  });
});
