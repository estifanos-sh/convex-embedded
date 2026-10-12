// Prints every registered domain's digest over the fixed parts `tool contract` derives the fixtures
// from (`tools/src/tool/contract/digests.py`), a line each: its name and its hex, as the package's
// own `Hasher` derives it from source.
import { resolve } from "node:path";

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

interface Registry {
  Domain: { ALL: readonly (readonly [string, Domain])[] };
  Keyed: { ALL: readonly (readonly [string, Domain])[] };
}

const packageRoot = resolve(process.argv[2]);
const load = async <T,>(path: string): Promise<T> =>
  (
    await runnerImport<T>(resolve(packageRoot, path), {
      configFile: false,
      logLevel: "silent",
      root: packageRoot,
    })
  ).module;

const { Hasher, Hex } = await load<Digest>("src/lib/digest.ts");
const { Domain, Keyed } = await load<Registry>("src/lib/domain.ts");

const text = new TextEncoder().encode("convex-embedded");
const fixed = Uint8Array.from({ length: 32 }, (_, at) => at);
const secret = Uint8Array.from({ length: 32 }, (_, at) => 32 + at);
const parts = (hasher: Hasher): string =>
  Hex.encode(hasher.bytes(new Uint8Array(0)).bytes(text).fixed(fixed).finish());

let out = "";
for (const [name, domain] of Domain.ALL) out += `${name} ${parts(new Hasher(domain))}\n`;
for (const [name, domain] of Keyed.ALL) out += `${name} ${parts(Hasher.keyed(domain, secret))}\n`;
process.stdout.write(out);
