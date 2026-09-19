import { existsSync, readFileSync, readdirSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { OPERATION_TYPES } from "../../../src/merge/operation.js";

// Manifest integrity does not establish that an implementation executes every fixture.
const protocol = new URL("../../../../../protocol/merge/", import.meta.url);
const readJson = (path: string): any => JSON.parse(readFileSync(new URL(path, protocol), "utf8"));

type ManifestFile = { readonly path: string };
const manifest = readJson("manifest.json") as {
  laws: string[];
  cases: ManifestFile[];
  binding: ManifestFile[];
  transitions: ManifestFile[];
  identity: ManifestFile[];
  maintenance: ManifestFile[];
  capsule: ManifestFile[];
  checkpoint: ManifestFile[];
  limits: ManifestFile[];
  hosted: ManifestFile[];
  codec: ManifestFile[];
  productionCodec: ManifestFile[];
  observation: ManifestFile[];
  projection: ManifestFile[];
  invalid: ManifestFile[];
};

const utf8 = new TextEncoder();

/** The corpus is ordered by UTF-8 bytes, which is neither a JavaScript string sort nor a locale. */
const compareUtf8 = (left: string, right: string): number => {
  const leftBytes = utf8.encode(left);
  const rightBytes = utf8.encode(right);
  const length = Math.min(leftBytes.length, rightBytes.length);
  for (let index = 0; index < length; index += 1) {
    const difference = leftBytes[index]! - rightBytes[index]!;
    if (difference !== 0) return difference;
  }
  return leftBytes.length - rightBytes.length;
};

const capsulePaths = new Set<string>();
const checkpointPaths = new Set([
  "maintenance/checkpoint-causal-context.json",
  "maintenance/checkpoint-normalized-adversarial.json",
  "maintenance/checkpoint-normalized-canonical-output.json",
  "maintenance/checkpoint-normalized-source-free.json",
  "maintenance/full-fold.json",
]);
const ownerOfMaintenancePath = (path: string): string =>
  capsulePaths.has(path) ? "capsule" : checkpointPaths.has(path) ? "checkpoint" : "maintenance";

function readPaths(directory: string, relative = directory): string[] {
  // An empty directory names the corpus root: its own JSON files, none of its subdirectories, and
  // never the manifest, which cannot list itself.
  if (directory === "")
    return readdirSync(protocol, { withFileTypes: true })
      .filter((entry) => !entry.isDirectory() && entry.name.endsWith(".json"))
      .map((entry) => entry.name)
      .filter((name) => name !== "manifest.json")
      .sort(compareUtf8);
  const url = new URL(`${relative}/`, protocol);
  if (!existsSync(url)) throw new Error(`missing merge corpus directory ${relative}`);
  const paths: string[] = [];
  for (const entry of readdirSync(url, { withFileTypes: true })) {
    const path = `${relative}/${entry.name}`;
    if (entry.isDirectory()) paths.push(...readPaths(directory, path));
    else if (entry.name.endsWith(".json")) paths.push(path);
  }
  return paths.sort(compareUtf8);
}

const sections: readonly [string, string, readonly ManifestFile[]][] = [
  ["binding", "binding", manifest.binding],
  ["cases", "cases", manifest.cases],
  ["transitions", "transitions", manifest.transitions],
  ["identity", "identity", manifest.identity],
  ["maintenance", "maintenance", manifest.maintenance],
  ["capsule", "maintenance", manifest.capsule],
  ["checkpoint", "maintenance", manifest.checkpoint],
  ["limits", "", manifest.limits],
  ["hosted", "hosted", manifest.hosted],
  ["codec", "codec", manifest.codec],
  ["production-codec", "production-codec", manifest.productionCodec],
  ["observation", "observation", manifest.observation],
  ["projection", "projection", manifest.projection],
  ["invalid", "invalid", manifest.invalid],
];

describe("the merge corpus manifest", () => {
  it("rejects a missing corpus directory", () => {
    expect(() => readPaths("missing")).toThrow("missing merge corpus directory missing");
  });

  for (const [section, directory, files] of sections) {
    it(`${section} lists exactly its JSON files on disk`, () => {
      expect(files.map(({ path }) => path)).toEqual(
        readPaths(directory).filter((path) =>
          directory === "maintenance" ? ownerOfMaintenancePath(path) === section : true,
        ),
      );
    });
  }

  it("leaves no corpus file outside the manifest", () => {
    const listed = new Set(sections.flatMap(([, , files]) => files.map(({ path }) => path)));
    const unlisted = [...new Set(sections.map(([, directory]) => directory))]
      .flatMap((directory) => readPaths(directory))
      .filter((path) => !listed.has(path))
      .sort(compareUtf8);
    expect(unlisted).toEqual([]);
  });
});

describe("what the corpus exercises", () => {
  it("gives every registered law an executable case", () => {
    const covered = new Set<string>();
    for (const { path } of manifest.cases) covered.add(readJson(path).law as string);
    for (const { path } of [...manifest.transitions, ...manifest.maintenance]) {
      for (const law of (readJson(path).laws as string[] | undefined) ?? []) covered.add(law);
    }
    expect(manifest.laws.filter((law) => !covered.has(law))).toEqual([]);
  });

  it("carries every operation the wire defines and every canonical value variant", () => {
    const operations = new Set<string>();
    const values = new Set<string>();
    const visitValue = (value: any): void => {
      if (value === null || typeof value !== "object" || typeof value.type !== "string") return;
      values.add(value.type);
      for (const item of (value.items as any[]) ?? []) visitValue(item);
      for (const entry of (value.entries as { value: unknown }[]) ?? []) visitValue(entry.value);
    };
    for (const { path } of [...manifest.cases, ...manifest.transitions]) {
      const fixture = readJson(path);
      const groups = [
        ...((fixture.groups as any[]) ?? []),
        ...((fixture.attempts as { group: unknown }[]) ?? []).map((attempt) => attempt.group),
      ];
      for (const group of groups as { operations: any[] }[]) {
        for (const operation of group.operations) {
          operations.add(operation.type as string);
          if ("value" in operation) visitValue(operation.value);
        }
      }
    }
    expect([...operations].sort()).toEqual([...OPERATION_TYPES].sort());
    // The corpus spells a value by its canonical domain, which the readable model shares: the
    // wire's `bigint` and `number` become `integer` and `float` once decoded.
    expect([...values].sort()).toEqual(
      [
        "array",
        "boolean",
        "bytes",
        "container",
        "float",
        "integer",
        "null",
        "object",
        "string",
      ].sort(),
    );
  });
});
