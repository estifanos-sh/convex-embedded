import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { expect, test } from "vitest";

test("runs benchmark TypeScript entrypoints through tsx", () => {
  const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
  const packageJson = JSON.parse(readFileSync(resolve(packageRoot, "package.json"), "utf8")) as {
    scripts: Record<string, string>;
  };
  const entries = Object.entries(packageJson.scripts).filter(
    ([name]) => name === "size" || name === "bench" || name.startsWith("bench:"),
  );

  expect(entries).not.toHaveLength(0);
  for (const [, command] of entries) expect(command).toMatch(/^tsx tests\/bench\/commands\//);
});
