import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import ts from "typescript";
import { describe, expect, test } from "vitest";

const packageRoot = join(dirname(fileURLToPath(import.meta.url)), "../..");
const convexRoot = resolve(packageRoot, "../..", "convex");

function exportedNames(module: string): string[] {
  const source = ts.createSourceFile(
    module,
    readFileSync(module, "utf8"),
    ts.ScriptTarget.ESNext,
    true,
  );
  const names: string[] = [];
  for (const statement of source.statements) {
    if (
      !ts.isVariableStatement(statement) ||
      !statement.modifiers?.some((modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword)
    )
      continue;
    for (const declaration of statement.declarationList.declarations) {
      if (ts.isIdentifier(declaration.name)) names.push(declaration.name.text);
      if (!ts.isObjectBindingPattern(declaration.name)) continue;
      for (const element of declaration.name.elements) {
        if (ts.isIdentifier(element.name)) names.push(element.name.text);
      }
    }
  }
  return names.sort();
}

function schemaTableNames(module: string): string[] {
  const source = ts.createSourceFile(
    module,
    readFileSync(module, "utf8"),
    ts.ScriptTarget.ESNext,
    true,
  );
  for (const statement of source.statements) {
    if (!ts.isVariableStatement(statement)) continue;
    for (const declaration of statement.declarationList.declarations) {
      const initializer = declaration.initializer;
      if (
        initializer === undefined ||
        !ts.isCallExpression(initializer) ||
        !ts.isIdentifier(initializer.expression) ||
        initializer.expression.text !== "defineEmbeddedSchema"
      )
        continue;
      const tables = initializer.arguments[0];
      if (!tables || !ts.isObjectLiteralExpression(tables)) continue;
      return tables.properties
        .flatMap((property) => {
          if (!ts.isPropertyAssignment(property) && !ts.isShorthandPropertyAssignment(property)) {
            return [];
          }
          const name = property.name;
          return ts.isIdentifier(name) || ts.isStringLiteral(name) ? [name.text] : [];
        })
        .sort();
    }
  }
  throw new Error(`No defineEmbeddedSchema call found in ${module}`);
}

describe("root Convex function surface", () => {
  test("keeps product tables separate from benchmark infrastructure", () => {
    expect(schemaTableNames(join(convexRoot, "schema.ts"))).toEqual([
      "attachments",
      "documents",
      "pins",
    ]);
    expect(exportedNames(join(convexRoot, "benchmark.ts"))).toEqual(["status"]);
  });

  test("exports only registrations and builder bindings from root modules", () => {
    expect(exportedNames(join(convexRoot, "documents.ts"))).toEqual([
      "body",
      "bodyApply",
      "del",
      "read",
      "write",
    ]);
    expect(exportedNames(join(convexRoot, "rev.ts"))).toEqual([
      "create",
      "get",
      "list",
      "remove",
      "restore",
    ]);
    expect(exportedNames(join(convexRoot, "embedded.ts"))).toEqual([
      "pull",
      "push",
      "remote",
      "replicated",
      "revisions",
      "upload",
    ]);
  });
});
