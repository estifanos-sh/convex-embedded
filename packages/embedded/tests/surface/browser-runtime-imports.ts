import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import ts from "typescript";
import { expect, test } from "vitest";

const leaderPath = fileURLToPath(
  new URL("../../src/browser/coordinator/leader.ts", import.meta.url),
);
const coordinatorPath = fileURLToPath(
  new URL("../../src/browser/coordinator/runtime.ts", import.meta.url),
);
const distDir = fileURLToPath(new URL("../../dist", import.meta.url));

function runtimeImports(path: string): { dynamic: number; staticValues: number } {
  const source = ts.createSourceFile(
    path,
    readFileSync(path, "utf8"),
    ts.ScriptTarget.ESNext,
    true,
  );
  let dynamic = 0;
  let staticValues = 0;
  const visit = (node: ts.Node): void => {
    if (
      ts.isImportDeclaration(node) &&
      ts.isStringLiteral(node.moduleSpecifier) &&
      node.moduleSpecifier.text === "../runtime" &&
      !node.importClause?.isTypeOnly
    ) {
      staticValues += 1;
    }
    if (
      ts.isCallExpression(node) &&
      node.expression.kind === ts.SyntaxKind.ImportKeyword &&
      ts.isStringLiteral(node.arguments[0]) &&
      node.arguments[0].text === "../runtime"
    ) {
      dynamic += 1;
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return { dynamic, staticValues };
}

test("coordinator keeps browser runtime loading lazy", () => {
  const imports = [runtimeImports(leaderPath), runtimeImports(coordinatorPath)];

  expect(imports.reduce((count, entry) => count + entry.staticValues, 0)).toBe(0);
  expect(imports.reduce((count, entry) => count + entry.dynamic, 0)).toBeGreaterThan(0);
});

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
