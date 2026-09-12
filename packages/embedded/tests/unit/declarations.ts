import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { expect, test } from "vitest";

import { declarationClosure } from "../testkit/declarations.js";

test("declaration closures reject a missing relative leaf", () => {
  const root = mkdtempSync(join(tmpdir(), "convex-embedded-declarations-"));
  try {
    writeFileSync(join(root, "entry.d.mts"), 'export { value } from "./missing.js";\n');
    expect(() => declarationClosure("entry.d.mts", root)).toThrow(
      "Missing relative declaration ./missing.js",
    );
  } finally {
    rmSync(root, { force: true, recursive: true });
  }
});
