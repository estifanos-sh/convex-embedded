import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import ts from "typescript";
import { expect, test } from "vitest";

const testkitBrowserPath = fileURLToPath(new URL("../testkit/browser", import.meta.url));
const benchPagePath = fileURLToPath(new URL("../bench/harness/page.ts", import.meta.url));
const benchCommandsPath = fileURLToPath(
  new URL("../bench/harness/browserCommands.ts", import.meta.url),
);

function sourceFile(filePath: string): ts.SourceFile {
  return ts.createSourceFile(
    filePath,
    readFileSync(filePath, "utf8"),
    ts.ScriptTarget.ESNext,
    true,
  );
}

function imports(source: ts.SourceFile): string[] {
  return source.statements.flatMap((statement) =>
    ts.isImportDeclaration(statement) && ts.isStringLiteral(statement.moduleSpecifier)
      ? [statement.moduleSpecifier.text]
      : [],
  );
}

function identifiers(source: ts.SourceFile): string[] {
  const names: string[] = [];
  const visit = (node: ts.Node): void => {
    if (ts.isIdentifier(node)) names.push(node.text);
    ts.forEachChild(node, visit);
  };
  visit(source);
  return names;
}

test("browser testkit remains independent from benchmark infrastructure", () => {
  const sources = readdirSync(testkitBrowserPath)
    .filter((name) => name.endsWith(".ts"))
    .map((name) => sourceFile(path.join(testkitBrowserPath, name)));

  expect(sources.flatMap(imports).filter((module) => module.includes("/bench/"))).toEqual([]);
  expect(sources.flatMap(identifiers).filter((name) => /Bench/.test(name))).toEqual([]);
});

test("browser benchmark infrastructure does not export correctness commands or installers", () => {
  const exportedNames = [benchPagePath, benchCommandsPath]
    .map(sourceFile)
    .flatMap(identifiers)
    .filter((name) =>
      ["embeddedMultiPage", "installEmbeddedPage", "installHostedDevicePage"].includes(name),
    );

  expect(exportedNames).toEqual([]);
});
