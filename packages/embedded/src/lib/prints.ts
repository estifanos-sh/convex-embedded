import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";
import { record } from "./record";
import type { Sip } from "./sip";
import { Writer } from "./writer";
import type { Fingerprint, Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Answered } from "../../../../docs/spec/sync/push.yaml";

/**
 * {@link Fingerprint}: rows' plain hashes and fingerprints, one writer and one hash kept for every
 * row a page's answer names, so a row costs its bytes and its blocks and allocates nothing else.
 */
export class Prints {
  readonly #out = new Writer(256);
  readonly #hasher = new Hasher(Domain.MEMBER);
  readonly #digest = new Uint8Array(32);
  readonly #print = this.#digest.subarray(0, 8);
  readonly #words = new DataView(this.#digest.buffer, 0, 8);
  static readonly #BAR = "|".charCodeAt(0);

  /** A row's body but its system fields, under the `plain` domain, as hex. */
  plain(value: unknown, omitted: readonly string[] = []): string {
    return Hex.encode(this.#hash(Domain.PLAIN, Prints.#body(value, omitted)));
  }

  /**
   * {@link Answered}: a row a record wrote, `null` once deleted, by the {@link Sip} hash under its
   * record's key of its name and then its body but its system fields as the value encoding writes
   * it, so it costs the body's encoding and no SHA-256 block. A row the record inserted is named by
   * its place among the record's inserts, a zero byte and that count; any other by its id as the
   * value encoding writes a string, whose length is never zero. Each string and field name of the
   * body `spelling` holds is hashed as the text it maps to.
   */
  wrote(
    sip: Sip,
    name: string | number,
    value: unknown,
    omitted: readonly string[],
    spelling: ReadonlyMap<string, string>,
  ): Uint8Array {
    const out = this.#out;
    out.clear();
    if (typeof name === "number") {
      out.byte(0);
      out.count(name);
    } else out.str(name);
    const fields = record(value);
    if (fields === undefined) out.value(value, spelling);
    else out.body(fields, omitted, spelling);
    return sip.hash(out.finish());
  }

  static #body(this: void, value: unknown, omitted: readonly string[]): unknown {
    const fields = record(value);
    if (fields === undefined) return value;
    const { _id: _named, _creationTime: _created, ...rest } = fields;
    for (const field of omitted) Reflect.deleteProperty(rest, field);
    return rest;
  }

  /** The first 8 bytes of the row's `member` digest. */
  member(
    table: string,
    rowId: string,
    plainHash: string,
    merge: readonly Record<string, unknown>[],
    files: readonly (readonly [string, string | null])[],
  ): Uint8Array {
    // Its fields in the order the encoding writes them, so the writer sorts none.
    return this.#hash(Domain.MEMBER, {
      files,
      merge: merge.map(({ cap: _sealed, ...manifest }) => manifest),
      plainHash,
      rowId,
      table,
    }).slice(0, 8);
  }

  /**
   * {@link Unreturned}: a withheld row's fingerprint, the two 32-bit lanes of cyrb53 over its
   * `WithheldRow` text's UTF-16 units, `table|rowId`, the second lane first; valid until this
   * writer's next hash.
   */
  withheld(table: string, rowId: string): Uint8Array {
    let first = 0xdeadbeef;
    let second = 0x41c6ce57;
    for (let at = 0; at < table.length; at += 1) {
      const unit = table.charCodeAt(at);
      first = Math.imul(first ^ unit, 0x9e3779b1);
      second = Math.imul(second ^ unit, 0x5f356495);
    }
    first = Math.imul(first ^ Prints.#BAR, 0x9e3779b1);
    second = Math.imul(second ^ Prints.#BAR, 0x5f356495);
    for (let at = 0; at < rowId.length; at += 1) {
      const unit = rowId.charCodeAt(at);
      first = Math.imul(first ^ unit, 0x9e3779b1);
      second = Math.imul(second ^ unit, 0x5f356495);
    }
    first = Math.imul(first ^ (first >>> 16), 0x85ebca6b);
    first ^= Math.imul(second ^ (second >>> 13), 0xc2b2ae35);
    second = Math.imul(second ^ (second >>> 16), 0x85ebca6b);
    second ^= Math.imul(first ^ (first >>> 13), 0xc2b2ae35);
    this.#words.setUint32(0, second);
    this.#words.setUint32(4, first);
    return this.#print;
  }

  #hash(domain: Domain, value: unknown): Uint8Array {
    this.#out.clear();
    this.#out.value(value);
    return this.#hasher.reset(domain).fixed(this.#out.finish()).finish(this.#digest);
  }
}
