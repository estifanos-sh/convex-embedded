import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { parseManifest, type ManifestFile } from "../src/conformance.js";

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const manifest = parseManifest(
  JSON.parse(readFileSync(new URL("manifest.json", protocol), "utf8")) as unknown,
);
const utf8 = new TextEncoder();
const quarantinedCandidates = new Set([
  "maintenance/checkpoint-normalized-adversarial.json",
  "maintenance/checkpoint-normalized-canonical-output.json",
  "maintenance/checkpoint-normalized-source-free.json",
]);
const capsulePaths = new Set(["maintenance/normalized-capsule-v1.json"]);
const checkpointPaths = new Set(["maintenance/checkpoint-causal-context.json"]);
const ownerOfMaintenancePath = (path: string): string =>
  capsulePaths.has(path) ? "capsule" : checkpointPaths.has(path) ? "checkpoint" : "maintenance";

function compareUtf8(left: string, right: string): number {
  const leftBytes = utf8.encode(left);
  const rightBytes = utf8.encode(right);
  const length = Math.min(leftBytes.length, rightBytes.length);
  for (let index = 0; index < length; index += 1) {
    const difference = leftBytes[index]! - rightBytes[index]!;
    if (difference !== 0) return difference;
  }
  return leftBytes.length - rightBytes.length;
}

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
  if (!existsSync(url)) return [];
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
  ["invalid", "invalid", manifest.invalid],
];

describe("CRDT corpus manifest integrity", () => {
  for (const [section, directory, files] of sections) {
    it(`${section} lists exactly its JSON files on disk`, () => {
      expect(files.map(({ path }) => path)).toEqual(
        readPaths(directory).filter(
          (path) =>
            !quarantinedCandidates.has(path) &&
            (directory === "maintenance" ? ownerOfMaintenancePath(path) === section : true),
        ),
      );
    });

    for (const file of files) {
      it(`${file.path} matches its SHA-256 digest`, () => {
        const digest = createHash("sha256")
          .update(readFileSync(new URL(file.path, protocol)))
          .digest("hex");
        expect(digest).toBe(file.sha256);
      });
    }
  }

  it("leaves only the named quarantined candidates outside the manifest", () => {
    const listed = new Set(sections.flatMap(([, , files]) => files.map(({ path }) => path)));
    const unlisted = [...new Set(sections.map(([, directory]) => directory))]
      .flatMap((directory) => readPaths(directory))
      .filter((path) => !listed.has(path))
      .sort(compareUtf8);
    expect(unlisted).toEqual([...quarantinedCandidates].sort(compareUtf8));
  });
});
