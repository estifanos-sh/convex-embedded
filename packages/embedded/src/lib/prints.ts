import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";
import { record } from "./record";
import { Writer } from "./writer";
import type { Fingerprint, Unreturned } from "../../../../docs/spec/sync/pages.yaml";

/**
 * {@link Fingerprint}: rows' plain hashes and fingerprints, one writer and one hash kept for every
 * row a page's answer names, so a row costs its bytes and its blocks and allocates nothing else.
 */
export class Prints {
  readonly #out = new Writer(256);
  readonly #hasher = new Hasher(Domain.MEMBER);
  static readonly #UTF8 = new TextEncoder();
  readonly #digest = new Uint8Array(32);
  readonly #print = this.#digest.subarray(0, 8);
  #text = new Uint8Array(64);

  /** A row's body but its system fields, under the `plain` domain, as hex. */
  plain(value: unknown, omitted: readonly string[] = []): string {
    const fields = record(value);
    if (fields === undefined) return Hex.encode(this.#hash(Domain.PLAIN, value));
    const { _id: _named, _creationTime: _created, ...rest } = fields;
    for (const field of omitted) Reflect.deleteProperty(rest, field);
    return Hex.encode(this.#hash(Domain.PLAIN, rest));
  }

  /** The first 8 bytes of the row's `member` digest. */
  member(
    table: string,
    rowId: string,
    plainHash: string,
    merge: readonly Record<string, unknown>[],
    files: readonly (readonly [string, string | null])[],
  ): Uint8Array {
    return this.#hash(Domain.MEMBER, {
      table,
      rowId,
      plainHash,
      merge: merge.map(({ cap: _sealed, ...manifest }) => manifest),
      files,
    }).slice(0, 8);
  }

  /**
   * {@link Unreturned}: the first 8 bytes of the `withheld` digest of the row's `WithheldRow` text,
   * its table and id in one hash; valid until this writer's next hash.
   */
  withheld(row: string): Uint8Array {
    if (this.#text.length < 3 * row.length) this.#text = new Uint8Array(3 * row.length);
    const { written } = Prints.#UTF8.encodeInto(row, this.#text);
    this.#hasher.reset(Domain.WITHHELD).fixed(this.#text.subarray(0, written)).finish(this.#digest);
    return this.#print;
  }

  #hash(domain: Domain, value: unknown): Uint8Array {
    this.#out.clear();
    this.#out.value(value);
    return this.#hasher.reset(domain).fixed(this.#out.finish()).finish(this.#digest);
  }
}
