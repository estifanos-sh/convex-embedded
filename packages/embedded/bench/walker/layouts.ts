/**
 * `walker layouts <path>`: the sealed layouts' two ports held to one reading ({@link Frozen}).
 * `bench-core scale layouts <path>` writes, for every frozen vector its sealer rows hold (each
 * keyring op's body, two whole entries, a wrap, an invite's escrow, a sender record, and the header
 * of an envelope of each place and of a sealed file), its bytes and what the Rust port
 * (`crates/seal/src/layout.rs`) reads of them. Each is read again here by the TypeScript port
 * (`src/lib/sealed.ts`), which the component decodes every entry, wrap and sender record with. A
 * vector is red when the two ports read it as different values, when this port writes what it read
 * as other bytes, when its entry's digest is another, or when a public it carries is named apart
 * ({@link Published}), and so is one this port's suite check refuses ({@link Suited}).
 */
import { readFileSync } from "node:fs";

import { Hasher, Hex } from "../../src/lib/digest";
import { Domain } from "../../src/lib/domain";
import { EmbeddedError } from "../../src/lib/error";
import { Published as Names } from "../../src/lib/published";
import { Reader } from "../../src/lib/reader";
import {
  type Op,
  type Public,
  readEntry,
  readHeader,
  readNamed,
  readOp,
  readSender,
  readWrap,
  writeEntry,
  writeHeader,
  writeNamed,
  writeOp,
  writePublic,
  writeSender,
  writeWrap,
} from "../../src/lib/sealed";
import { Suite } from "../../src/lib/suite";
import { Writer } from "../../src/lib/writer";
import type { Frozen, Suited } from "../../../../docs/spec/fields/sealed.yaml";
import type { Published } from "../../../../docs/spec/sync/seal.yaml";

/** What this port makes of a vector's bytes. */
interface Read {
  /** The value it decodes. */
  readonly read: unknown;
  /** The bytes it writes that value as. */
  readonly written: Uint8Array;
  /** The publics the value carries. */
  readonly publics: readonly Public[];
  /** The suite its bytes lead with, where its layout leads with one. */
  readonly suite?: number | undefined;
  readonly digest?: string;
}

export class Layouts {
  readonly #lines: string[] = [];
  #red = 0;

  constructor(private readonly path: string) {}

  /** Every vector read again; whether each was read as the Rust port read it. */
  check(): boolean {
    let vectors = 0;
    for (const line of readFileSync(this.path, "utf8").split("\n")) {
      if (line === "") continue;
      vectors += 1;
      const parsed: unknown = JSON.parse(line);
      const record = new Map(Object.entries(Object(parsed)));
      const name = String(record.get("name"));
      const apart = Layouts.#apart(record);
      if (apart.length > 0) this.#red += 1;
      this.#lines.push(
        `gate ${JSON.stringify({ gate: `layouts ${name} reads in TypeScript as the Rust port reads it`, pass: apart.length === 0, ...(apart.length === 0 ? {} : { apart }) })}`,
      );
    }
    for (const line of this.#lines) process.stdout.write(`${line}\n`);
    process.stdout.write(`layouts: ${vectors} vector(s), ${this.#red} read apart\n`);
    return vectors > 0 && this.#red === 0;
  }

  /** What of a vector's line this port reads apart from it; nothing where the ports agree. */
  static #apart(this: void, record: ReadonlyMap<string, unknown>): string[] {
    const bytes = Hex.decode(String(record.get("bytes")));
    if (bytes === undefined) return ["bytes"];
    let seen: Read;
    try {
      seen = Layouts.#read(String(record.get("layout")), bytes);
    } catch (error) {
      if (!(error instanceof EmbeddedError)) throw error;
      return [`refused: ${error.message}`];
    }
    const same = (a: unknown, b: unknown): boolean =>
      JSON.stringify(Layouts.#spelled(a)) === JSON.stringify(Layouts.#spelled(b));
    const names = seen.publics.map((each) => {
      const out = new Writer();
      writePublic(out, each);
      return Names.decode(out.finish());
    });
    return [
      ...(same(seen.read, record.get("read")) ? [] : ["read"]),
      ...(Hex.encode(seen.written) === record.get("bytes") ? [] : ["written"]),
      ...(same(seen.suite, record.get("suite")) ? [] : ["suite"]),
      ...(seen.digest === record.get("digest") ? [] : ["digest"]),
      ...(same(names, record.get("names") ?? []) ? [] : ["names"]),
    ];
  }

  /** `bytes` read as `layout`: whole, or an envelope's header before its sealed bytes. */
  static #read(this: void, layout: string, bytes: Uint8Array): Read {
    const input = new Reader(bytes);
    const out = new Writer();
    if (layout === "op") {
      const read = readOp(input);
      input.finish();
      writeOp(out, read);
      return { read, written: out.finish(), publics: Layouts.#publics(read) };
    }
    const suite = Suite.decode(bytes);
    if (layout === "entry") {
      const read = readEntry(input);
      input.finish();
      writeEntry(out, read);
      return {
        read,
        written: out.finish(),
        publics: Layouts.#publics(read.body.op),
        suite,
        digest: Hex.encode(new Hasher(Domain.SEAL_ENTRY).fixed(bytes).finish()),
      };
    }
    if (layout === "wrap") {
      const read = readWrap(input);
      input.finish();
      writeWrap(out, read);
      return { read, written: out.finish(), publics: [], suite };
    }
    if (layout === "sender") {
      const read = readSender(input);
      input.finish();
      writeSender(out, read);
      return { read, written: out.finish(), publics: [], suite };
    }
    const header = readHeader(input);
    writeHeader(out, header);
    const named = layout === "row" ? undefined : readNamed(input);
    if (named !== undefined) writeNamed(out, named);
    const sealed = input.rest;
    out.raw(sealed);
    return {
      read: { header, named, sealed: sealed.length },
      written: out.finish(),
      publics: [],
      suite,
    };
  }

  static #publics(this: void, op: Op): Public[] {
    switch (op.op) {
      case "key":
      case "invite":
        return [op.recipient];
      case "root":
      case "add":
        return op.public === undefined ? [] : [op.public];
      case "reset":
      case "linked":
      case "approved":
        return [op.public];
      default:
        return [];
    }
  }

  /** A value as a line spells it: bytes in hex, an absent field left out, fields in one order. */
  static #spelled(this: void, value: unknown): unknown {
    if (value instanceof Uint8Array) return Hex.encode(value);
    if (Array.isArray(value)) return value.map((each: unknown) => Layouts.#spelled(each));
    if (typeof value !== "object" || value === null) return value;
    return Object.fromEntries(
      Object.entries(value)
        .filter(([, field]) => field !== undefined)
        .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
        .map(([field, each]: [string, unknown]) => [field, Layouts.#spelled(each)]),
    );
  }
}
