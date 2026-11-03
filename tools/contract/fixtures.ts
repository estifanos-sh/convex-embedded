// Prints every registered domain's digest over the fixed parts `digests.ts` derives the fixtures
// from, a line each: its name and its hex, as the package's own `Hasher` derives it from source.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { jsonToConvex, type JSONValue } from "convex/values";

import { runnerImport } from "vite-plus";

interface Domain {
  readonly bytes: Uint8Array;
}

interface Hasher {
  bytes(part: Uint8Array): Hasher;
  fixed(part: Uint8Array): Hasher;
  finish(): Uint8Array;
}

interface Digest {
  Hasher: { new (domain: Domain): Hasher; keyed(domain: Domain, secret: Uint8Array): Hasher };
  Hex: { encode(bytes: Uint8Array): string };
}

interface Hashes {
  hashDocument: (value: unknown, omitted: readonly string[]) => string;
  fingerprint: (
    table: string,
    rowId: string,
    plain: string,
    merge: readonly Record<string, unknown>[],
    files: readonly (readonly [string, string | null])[],
  ) => Uint8Array;
}

interface Fixture {
  change: {
    table: string;
    rowId: string;
    fields: Record<string, JSONValue>;
    merge: { [key: string]: JSONValue }[];
    files: string[];
  };
  files: { storageId: string; file: { sha256: string } | null }[];
  merged: string[];
  moved: { field: string; from: number; to: number };
}

interface Registry {
  Domain: { ALL: readonly (readonly [string, Domain])[] };
  Keyed: { ALL: readonly (readonly [string, Domain])[] };
}

const packageRoot = resolve(process.argv[2]);
const load = async <T>(path: string): Promise<T> =>
  (
    await runnerImport<T>(resolve(packageRoot, path), {
      configFile: false,
      logLevel: "silent",
      root: packageRoot,
    })
  ).module;

const { Hasher, Hex } = await load<Digest>("src/lib/digest.ts");
const { Domain, Keyed } = await load<Registry>("src/lib/domain.ts");

if (process.argv[3] !== undefined) {
  const { hashDocument, fingerprint } = await load<Hashes>("src/lib/hash.ts");
  const fixture: Fixture = JSON.parse(readFileSync(process.argv[3], "utf8"));
  const { change, files, merged, moved } = fixture;
  const fields: Record<string, unknown> = Object.fromEntries(
    Object.entries(change.fields).map(([name, value]) => [name, jsonToConvex(value)]),
  );
  fields._id = change.rowId;
  for (const field of merged) fields[field] = "merged";
  const plain = hashDocument(fields, merged);
  const digests = new Map(files.map(({ storageId, file }) => [storageId, file?.sha256 ?? null]));
  const manifests = change.merge.map((manifest) =>
    Object.fromEntries(Object.entries(manifest).map(([key, value]) => [key, jsonToConvex(value)])),
  );
  const named = change.files.map((id) => [id, digests.get(id) ?? null] as const);
  const print = fingerprint(change.table, change.rowId, plain, manifests, named);
  const after = manifests.map((manifest) =>
    manifest.field === moved.field && manifest.seq === moved.from
      ? { ...manifest, seq: moved.to }
      : manifest,
  );
  const shifted = fingerprint(change.table, change.rowId, plain, after, named);
  process.stdout.write(`ROW ${plain} ${Hex.encode(print)}\nMOVED ${Hex.encode(shifted)}\n`);
  process.exit(0);
}

const text = new TextEncoder().encode("convex-embedded");
const fixed = Uint8Array.from({ length: 32 }, (_, at) => at);
const secret = Uint8Array.from({ length: 32 }, (_, at) => 32 + at);
const parts = (hasher: Hasher): string =>
  Hex.encode(hasher.bytes(new Uint8Array(0)).bytes(text).fixed(fixed).finish());

let out = "";
for (const [name, domain] of Domain.ALL) out += `${name} ${parts(new Hasher(domain))}\n`;
for (const [name, domain] of Keyed.ALL) out += `${name} ${parts(Hasher.keyed(domain, secret))}\n`;
process.stdout.write(out);
