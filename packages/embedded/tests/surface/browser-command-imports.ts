import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import ts from "typescript";
import { expect, test } from "vitest";

const browserCommandPath = fileURLToPath(new URL("../commands/browser.ts", import.meta.url));

test("the direct browser command imports its TypeScript environment module", () => {
  const source = ts.createSourceFile(
    browserCommandPath,
    readFileSync(browserCommandPath, "utf8"),
    ts.ScriptTarget.ESNext,
    true,
  );
  const imports = source.statements.flatMap((statement) =>
    ts.isImportDeclaration(statement) && ts.isStringLiteral(statement.moduleSpecifier)
      ? [statement.moduleSpecifier.text]
      : [],
  );

  expect(imports).toContain("../config/environment.ts");
  expect(imports).not.toContain("../config/environment.js");
});
