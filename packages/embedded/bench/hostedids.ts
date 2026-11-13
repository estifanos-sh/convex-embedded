import { fileURLToPath } from "node:url";

import { runnerImport } from "vite-plus";

import type { Spelled } from "../../../docs/spec/storage/ids.md";

/**
 * {@link Spelled}: `TableNumber.decode` against convex-backend's own `DeveloperDocumentId::decode`
 * (`crates/value/src/id_v6.rs` and `base32.rs` at e8a049cd, ported as `Convex` below) on drawn
 * ids of each kind, and the time a decode takes on this host.
 */
const root = fileURLToPath(new URL("../", import.meta.url));
const load = async <T>(path: string): Promise<T> =>
  (await runnerImport<T>(`${root}${path}`, { configFile: false, logLevel: "silent", root })).module;

const { TableNumber } = await load<{
  TableNumber: {
    decode(id: string): number | undefined;
    encode(number: number, internal: Uint8Array): string;
  };
}>("src/lib/table.ts");
const { Minted } = await load<{ Minted: { text(table: string, bits: Uint8Array): string } }>(
  "src/lib/minted.ts",
);

const ALPHABET = "0123456789abcdefghjkmnpqrstvwxyz";

class Convex {
  static fletcher16(bytes: readonly number[]): number {
    let c0 = 0;
    let c1 = 0;
    for (const byte of bytes) {
      c0 = (c0 + byte) & 0xff;
      c1 = (c1 + c0) & 0xff;
    }
    return (c1 << 8) | c0;
  }

  static encodedLength(length: number): number {
    return Math.floor(length / 5) * 8 + [0, 2, 4, 5, 7][length % 5];
  }

  static base32(bytes: readonly number[]): string {
    let text = "";
    for (let at = 0; at < bytes.length; at += 5) {
      let block = 0n;
      for (let index = 0; index < 5; index++)
        block = (block << 8n) | BigInt(bytes[at + index] ?? 0);
      for (let index = 0; index < 8; index++)
        text += ALPHABET[Number((block >> BigInt(35 - index * 5)) & 31n)];
    }
    return text.slice(0, Convex.encodedLength(bytes.length));
  }

  static unbase32(text: string): number[] | undefined {
    const out: number[] = [];
    for (let at = 0; at < text.length; at += 8) {
      const indexes = Array.from({ length: 8 }, () => 0);
      for (let index = 0; index < 8 && at + index < text.length; index++) {
        const found = ALPHABET.indexOf(text[at + index] ?? "");
        if (found < 0) return undefined;
        indexes[index] = found;
      }
      const [a = 0, b = 0, c = 0, d = 0, e = 0, f = 0, g = 0, h = 0] = indexes;
      out.push(
        ((a << 3) | (b >> 2)) & 0xff,
        ((b << 6) | (c << 1) | (d >> 4)) & 0xff,
        ((d << 4) | (e >> 1)) & 0xff,
        ((e << 7) | (f << 2) | (g >> 3)) & 0xff,
        ((g << 5) | h) & 0xff,
      );
    }
    return out.slice(0, Math.floor((text.length * 5) / 8));
  }

  static vint(number: number): number[] {
    const out: number[] = [];
    let rest = number;
    while (rest >= 0x80) {
      out.push((rest & 0x7f) | 0x80);
      rest = Math.floor(rest / 0x80);
    }
    out.push(rest);
    return out;
  }

  static encode(table: number, internal: readonly number[]): string {
    const bytes = [...Convex.vint(table), ...internal];
    const footer = Convex.fletcher16(bytes);
    return Convex.base32([...bytes, footer & 0xff, footer >> 8]);
  }

  /** The table number `DeveloperDocumentId::decode` reads from `text`, or `undefined` where it errs. */
  static decode(text: string): number | undefined {
    if (text.length < Convex.encodedLength(19) || text.length > Convex.encodedLength(23))
      return undefined;
    const bytes = Convex.unbase32(text);
    if (bytes === undefined) return undefined;
    let table = 0;
    let at = 0;
    for (let index = 0; ; index++) {
      if (index >= 5) return undefined;
      const byte = bytes[at];
      if (byte === undefined) return undefined;
      at++;
      table = (table | ((byte & 0x7f) << (index * 7))) >>> 0;
      if (byte < 0x80) break;
    }
    if (table === 0) return undefined;
    const internal = bytes.slice(at, at + 16);
    if (internal.length !== 16) return undefined;
    const footer = bytes.slice(at + 16, at + 18);
    if (footer.length !== 2) return undefined;
    if (Convex.fletcher16(bytes.slice(0, at + 16)) !== (((footer[1] ?? 0) << 8) | (footer[0] ?? 0)))
      return undefined;
    if (at + 18 !== bytes.length) return undefined;
    return Convex.encode(table, internal) === text ? table : undefined;
  }
}

let seed = 11;
const draw = (below: number): number => {
  seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
  return (seed >>> 8) % below;
};
const internal = (): Uint8Array => Uint8Array.from({ length: 16 }, () => draw(256));
const tables = [1, 127, 128, 10_001, 10_002, 16_383, 16_384, 2_097_152, 0x7fff_ffff, 0xffff_ffff];
const table = (): number => tables[draw(tables.length)] ?? 1;

const kinds: Record<string, (number: number) => string> = {
  valid: (number) => TableNumber.encode(number, internal()),
  wrongTable: (number) => TableNumber.encode(number === 10_001 ? 10_002 : 10_001, internal()),
  substituted: (number) => {
    const id = TableNumber.encode(number, internal());
    const at = draw(id.length);
    return id.slice(0, at) + (ALPHABET[draw(32)] ?? "0") + id.slice(at + 1);
  },
  truncated: (number) => {
    const id = TableNumber.encode(number, internal());
    return id.slice(0, draw(id.length));
  },
  extended: (number) => TableNumber.encode(number, internal()) + (ALPHABET[draw(32)] ?? "0"),
  nonMinimal: (number) => {
    const bytes = [...Convex.vint(number)];
    const last = bytes.length - 1;
    bytes[last] = (bytes[last] ?? 0) | 0x80;
    bytes.push(0, ...internal());
    const footer = Convex.fletcher16(bytes);
    return Convex.base32([...bytes, footer & 0xff, footer >> 8]);
  },
  uppercase: (number) => TableNumber.encode(number, internal()).toUpperCase(),
  minted: () => Minted.text("notes", internal()),
  drawn: () => Array.from({ length: 31 + draw(7) }, () => ALPHABET[draw(32)] ?? "0").join(""),
};

const PER_KIND = 50_000;
let differ = 0;
for (const [kind, spell] of Object.entries(kinds)) {
  let held = 0;
  let disagreed = 0;
  for (let at = 0; at < PER_KIND; at++) {
    const number = table();
    const id = spell(number);
    const convex = Convex.decode(id) === number;
    const ours = TableNumber.decode(id) === number;
    if (convex) held++;
    if (convex !== ours) {
      disagreed++;
      if (disagreed <= 3) console.log(`differ ${kind}: ${id} convex ${convex} ours ${ours}`);
    }
  }
  differ += disagreed;
  console.log(
    `${kind}: ${PER_KIND} ids, ${held} of the table by Convex's decode, ${disagreed} differ`,
  );
}

const ids = Array.from({ length: 10_000 }, () => TableNumber.encode(table(), internal()));
const ROUNDS = 50;
let found = 0;
const started = performance.now();
for (let round = 0; round < ROUNDS; round++)
  for (const id of ids) if (TableNumber.decode(id) !== undefined) found++;
const elapsed = performance.now() - started;
console.log(
  `decode: ${((elapsed * 1000) / (ROUNDS * ids.length)).toFixed(3)} us an id over ${found} valid ids`,
);
process.exitCode = differ === 0 ? 0 : 1;
