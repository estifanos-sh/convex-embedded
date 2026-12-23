import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";
import { record } from "./record";
import type { Sip } from "./sip";
import { Writer } from "./writer";
import type { Fingerprint } from "../../../../docs/spec/sync/pages.yaml";
import type { Answered } from "../../../../docs/spec/sync/push.yaml";

/** {@link Fingerprint} */
export class Prints {
  readonly #out = new Writer(256);
  readonly #hasher = new Hasher(Domain.MEMBER);
  readonly #digest = new Uint8Array(32);

  /** {@link Fingerprint} */
  plain(value: unknown, omitted: readonly string[] = []): string {
    return Hex.encode(this.#hash(Domain.PLAIN, Prints.#body(value, omitted)));
  }

  /** {@link Answered} */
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

  /** {@link Fingerprint} */
  member(
    table: string,
    rowId: string,
    plainHash: string,
    merge: readonly Record<string, unknown>[],
    files: readonly (readonly [string, string | null])[],
    units: ArrayBuffer | undefined,
    { lineage, refs }: { readonly lineage?: string; readonly refs?: ArrayBuffer },
  ): Uint8Array {
    // docs/spec/runtime/value.yaml, Encoded
    return this.#hash(Domain.MEMBER, {
      files,
      ...(lineage === undefined ? {} : { lineage }),
      merge: merge.map(({ cap: _sealed, ...manifest }) => manifest),
      plainHash,
      ...(refs === undefined ? {} : { refs }),
      rowId,
      table,
      ...(units === undefined ? {} : { units }),
    }).slice(0, 8);
  }

  #hash(domain: Domain, value: unknown): Uint8Array {
    this.#out.clear();
    this.#out.value(value);
    return this.#hasher.reset(domain).fixed(this.#out.finish()).finish(this.#digest);
  }
}
