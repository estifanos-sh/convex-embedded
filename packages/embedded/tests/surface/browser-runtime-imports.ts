import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import ts from "typescript";
import { expect, test } from "vitest";

const leaderPath = fileURLToPath(
  new URL("../../src/browser/coordinator/leader.ts", import.meta.url),
);
const coordinatorPath = fileURLToPath(
  new URL("../../src/browser/coordinator/runtime.ts", import.meta.url),
);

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
