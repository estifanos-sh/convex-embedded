import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { expect, test } from "vitest";

const distDir = fileURLToPath(new URL("../../dist", import.meta.url));

/**
 * The worker entry runs `Coordinator.open` when it is evaluated. A chunk the coordinator loads
 * lazily must not import back into the entry: a dev server serves the entry under its worker
 * URL and the chunk's import under the plain one, so the entry would evaluate twice and the
 * second `Coordinator.open` would replace the message handler with one that knows no runtime.
 */
test("no chunk imports the browser worker entry", () => {
  const importers = readdirSync(distDir)
    .filter((name) => name.endsWith(".mjs") && name !== "browser-embedded.mjs")
    .filter((name) =>
      /^import\b.*["']\.\/browser-embedded\.mjs["']/m.test(
        readFileSync(join(distDir, name), "utf8"),
      ),
    );
  expect(importers).toEqual([]);
  expect(readFileSync(join(distDir, "browser-embedded.mjs"), "utf8")).not.toMatch(
    /^export\s*\{\s*[^}\s]/m,
  );
});
