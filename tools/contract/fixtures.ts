// Prints every registered domain's digest over the fixed parts `digests.ts` derives the fixtures
// from, a line each: its name and its hex, as the package's own `Hasher` derives it from source.
// With a row fixture, its plain hash and fingerprint as a page names it; with `answered` and
// `answered.json`, each pushed row's print as the deployment names it.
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

interface Prints {
  plain(value: unknown, omitted: readonly string[]): string;
  member(
    table: string,
    rowId: string,
    plain: string,
    merge: readonly Record<string, unknown>[],
    files: readonly (readonly [string, string | null])[],
    units: ArrayBuffer | undefined,
    inline: { readonly lineage?: string; readonly refs?: ArrayBuffer },
  ): Uint8Array;
}

interface Fixture {
  change: {
    table: string;
    rowId: string;
    fields: Record<string, JSONValue>;
    files: string[];
    lineage: string;
    refs: { $bytes: string };
  };
  files: { storageId: string; file: { sha256: string } | null }[];
}

interface Digests {
  Digests: new (
    rows: ArrayBuffer | undefined,
    minted: ReadonlyMap<string, string>,
    seed: string,
    inserted: ReadonlyMap<string, number>,
  ) => {
    digest(
      rowId: string,
      row: Record<string, unknown> | null,
      omitted: readonly string[],
    ): Uint8Array;
  };
}

interface Answered {
  seed: string;
  rows: {
    table: string;
    rowId: string;
    minted?: string;
    /** Its place among the record's inserts, where the record inserted it, as decimal text. */
    place?: string;
    merge: string[];
    row?: Record<string, JSONValue>;
  }[];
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

if (process.argv[3] === "answered" && process.argv[4] !== undefined) {
  const { Digests } = await load<Digests>("src/server/digests.ts");
  const fixture: Answered = JSON.parse(readFileSync(process.argv[4], "utf8"));
  const digests = new Digests(
    undefined,
    new Map(
      fixture.rows.flatMap(({ rowId, minted }) =>
        minted === undefined ? [] : [[rowId, minted] as const],
      ),
    ),
    fixture.seed,
    new Map(
      fixture.rows.flatMap(({ rowId, place }) =>
        place === undefined ? [] : [[rowId, Number(place)] as const],
      ),
    ),
  );
  let out = "";
  for (const [at, { rowId, merge, row }] of fixture.rows.entries()) {
    const fields =
      row === undefined
        ? null
        : Object.fromEntries(
            Object.entries(row).map(([name, value]) => [name, jsonToConvex(value)]),
          );
    out += `ANSWERED ${at} ${Hex.encode(digests.digest(rowId, fields, merge))}\n`;
  }
  process.stdout.write(out);
  process.exit(0);
}

if (process.argv[3] !== undefined) {
  const prints = new (await load<{ Prints: new () => Prints }>("src/lib/prints.ts")).Prints();
  const fixture: Fixture = JSON.parse(readFileSync(process.argv[3], "utf8"));
  const { change, files } = fixture;
  const fields: Record<string, unknown> = Object.fromEntries(
    Object.entries(change.fields).map(([name, value]) => [name, jsonToConvex(value)]),
  );
  fields._id = change.rowId;
  const plain = prints.plain(fields, []);
  const digests = new Map(files.map(({ storageId, file }) => [storageId, file?.sha256 ?? null]));
  const named = change.files.map((id) => [id, digests.get(id) ?? null] as const);
  const refs = jsonToConvex(change.refs);
  if (!(refs instanceof ArrayBuffer)) throw new Error("the row fixture's refs are no bytes");
  const print = prints.member(change.table, change.rowId, plain, [], named, undefined, {
    lineage: change.lineage,
    refs,
  });
  process.stdout.write(`ROW ${plain} ${Hex.encode(print)}\n`);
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
