import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import ts from "typescript";
import { expect, test } from "vitest";

const browserCommandPath = fileURLToPath(new URL("../commands/browser.ts", import.meta.url));
const browserHarnessCommandPath = fileURLToPath(
  new URL("../browser/harness/commands.ts", import.meta.url),
);
const replicationCommandPath = fileURLToPath(
  new URL("../replication/harness/commands.ts", import.meta.url),
);

function sourceImports(filePath: string): string[] {
  const source = ts.createSourceFile(
    filePath,
    readFileSync(filePath, "utf8"),
    ts.ScriptTarget.ESNext,
    true,
  );
  return source.statements.flatMap((statement) =>
    ts.isImportDeclaration(statement) && ts.isStringLiteral(statement.moduleSpecifier)
      ? [statement.moduleSpecifier.text]
      : [],
  );
}

test("the direct browser command imports its TypeScript environment module", () => {
  const imports = sourceImports(browserCommandPath);

  expect(imports).toContain("../config/environment.ts");
  expect(imports).not.toContain("../config/environment.js");
});

test("correctness browser commands do not import benchmark harnesses", () => {
  const imports = [browserHarnessCommandPath, replicationCommandPath].flatMap(sourceImports);

  expect(imports.filter((module) => module.includes("bench/harness"))).toEqual([]);
});
