import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import ts from "typescript";
import { expect, test } from "vitest";

const testkitBrowserPath = fileURLToPath(new URL("../testkit/browser", import.meta.url));
const benchPagePath = fileURLToPath(new URL("../bench/harness/page.ts", import.meta.url));
const hostedBenchHarnessPath = fileURLToPath(
  new URL("../bench/harness/hosted.ts", import.meta.url),
);
const benchCommandsPath = fileURLToPath(
  new URL("../bench/harness/browserCommands.ts", import.meta.url),
);
const correctnessConfigPaths = [
  new URL("../config/browser.ts", import.meta.url),
  new URL("../config/webkit.ts", import.meta.url),
  new URL("../config/replication.ts", import.meta.url),
].map((url) => fileURLToPath(url));
const benchmarkConfigPaths = [
  new URL("../bench/config/browser.ts", import.meta.url),
  new URL("../bench/config/hosted.ts", import.meta.url),
].map((url) => fileURLToPath(url));
const viteConfigPath = fileURLToPath(new URL("../vite.config.ts", import.meta.url));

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

function stringLiterals(source: ts.SourceFile): string[] {
  const values: string[] = [];
  const visit = (node: ts.Node): void => {
    if (ts.isStringLiteral(node)) values.push(node.text);
    ts.forEachChild(node, visit);
  };
  visit(source);
  return values;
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
  expect(
    sources
      .flatMap(identifiers)
      .filter((name) => /Timing|Measurement|openTimed|firstRemoteEvent/.test(name)),
  ).toEqual([]);
});

test("hosted open measurement is benchmark-owned", () => {
  const names = identifiers(sourceFile(hostedBenchHarnessPath));

  expect(names).toContain("HostedOpenTiming");
  expect(names).toContain("hostedOpenTimed");
  expect(names).toContain("firstRemoteEventAfterOpenMs");
});

test("correctness configs do not own or select benchmark projects", () => {
  const sources = correctnessConfigPaths.map(sourceFile);

  expect(
    sources
      .flatMap(imports)
      .filter((module) => module.includes("/bench/") || module.includes("bench-options")),
  ).toEqual([]);
  expect(sources.flatMap(identifiers).filter((name) => /Bench/.test(name))).toEqual([]);
  expect(sources.flatMap(stringLiterals).filter((value) => value.includes("tests/bench/"))).toEqual(
    [],
  );
});

test("benchmark projects are defined and wired from benchmark-owned configs", () => {
  const [browser, hosted] = benchmarkConfigPaths.map(sourceFile);
  const vite = sourceFile(viteConfigPath);

  expect(identifiers(browser!).filter((name) => name === "browserBenchProject")).toHaveLength(1);
  expect(identifiers(hosted!).filter((name) => name === "hostedBenchProject")).toHaveLength(1);
  expect(imports(vite).filter((module) => module.startsWith("./bench/config/"))).toEqual([
    "./bench/config/browser.js",
    "./bench/config/hosted.js",
  ]);
  expect(imports(vite)).toContain("./config/replication.js");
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
