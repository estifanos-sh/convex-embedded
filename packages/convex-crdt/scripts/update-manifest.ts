import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";

type ManifestFile = { path: string; sha256: string };
type Manifest = {
  format: string;
  laws: unknown;
  cases: unknown;
  binding: unknown;
  transitions: unknown;
  identity: unknown;
  maintenance: unknown;
  capsule: unknown;
  hosted: unknown;
  codec: unknown;
  productionCodec: unknown;
  invalid: unknown;
};

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const manifestUrl = new URL("manifest.json", protocol);
const utf8 = new TextEncoder();
const quarantinedCandidates = new Set([
  "maintenance/checkpoint-causal-context.json",
  "maintenance/checkpoint-normalized-adversarial.json",
  "maintenance/checkpoint-normalized-canonical-output.json",
  "maintenance/checkpoint-normalized-source-free.json",
]);
const capsulePaths = new Set(["maintenance/normalized-capsule-v1.json"]);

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

function readDirectory(directory: string, relative = directory): ManifestFile[] {
  const url = new URL(`${relative}/`, protocol);
  if (!existsSync(url)) return [];
  const files: ManifestFile[] = [];
  for (const entry of readdirSync(url, { withFileTypes: true })) {
    const path = `${relative}/${entry.name}`;
    if (entry.isDirectory()) files.push(...readDirectory(directory, path));
    else if (entry.isFile() && entry.name.endsWith(".json")) {
      if (quarantinedCandidates.has(path)) continue;
      const bytes = readFileSync(new URL(path, protocol));
      files.push({ path, sha256: createHash("sha256").update(bytes).digest("hex") });
    } else if (path === "maintenance/README.md") {
      continue;
    } else throw new Error(`${path} is not a regular JSON corpus file`);
  }
  return files.sort((left, right) => compareUtf8(left.path, right.path));
}

const current = JSON.parse(readFileSync(manifestUrl, "utf8")) as Manifest;
const updated: Manifest = {
  format: current.format,
  laws: current.laws,
  cases: readDirectory("cases"),
  binding: readDirectory("binding"),
  transitions: readDirectory("transitions"),
  identity: readDirectory("identity"),
  maintenance: readDirectory("maintenance").filter(({ path }) => !capsulePaths.has(path)),
  capsule: readDirectory("maintenance").filter(({ path }) => capsulePaths.has(path)),
  hosted: readDirectory("hosted"),
  codec: readDirectory("codec"),
  productionCodec: readDirectory("production-codec"),
  invalid: readDirectory("invalid"),
};
writeFileSync(manifestUrl, `${JSON.stringify(updated, null, 2)}\n`);
