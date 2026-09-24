import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "node:test";

import { deploymentUrl, requireDeploymentUrl } from "../../../config/deployment";

void describe("demo deployment configuration", () => {
  void it("uses process overrides before the shared root environment", () => {
    const root = mkdtempSync(join(tmpdir(), "convex-embedded-deployment-"));
    writeFileSync(join(root, ".env.local"), "VITE_CONVEX_URL=https://root.convex.cloud\n");
    try {
      assert.equal(
        deploymentUrl(root, { VITE_CONVEX_URL: " https://override.convex.cloud " }),
        "https://override.convex.cloud",
      );
      assert.equal(
        deploymentUrl(root, { CONVEX_URL: " https://process.convex.cloud " }),
        "https://process.convex.cloud",
      );
    } finally {
      rmSync(root, { force: true, recursive: true });
    }
  });

  void it("reads the repository root env file without an Expo-local copy", (context) => {
    const root = mkdtempSync(join(tmpdir(), "convex-embedded-deployment-"));
    context.after(() => rmSync(root, { force: true, recursive: true }));
    writeFileSync(
      join(root, ".env.local"),
      "CONVEX_DEPLOYMENT=dev:ignored\nVITE_CONVEX_URL=https://shared.convex.cloud\n",
    );

    assert.equal(deploymentUrl(root, {}), "https://shared.convex.cloud");
  });

  void it("fails clearly when the shared deployment is missing", (context) => {
    const root = mkdtempSync(join(tmpdir(), "convex-embedded-deployment-"));
    context.after(() => rmSync(root, { force: true, recursive: true }));

    assert.throws(() => requireDeploymentUrl(root, {}), /Set VITE_CONVEX_URL/);
  });
});
