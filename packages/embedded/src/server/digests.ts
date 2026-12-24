import type { GenericDocument } from "convex/server";
import type { Infer } from "convex/values";

import { Value } from "../client/value";
import { Domain } from "../lib/domain";
import { Pointer } from "../lib/pointer";
import { Prints } from "../lib/prints";
import { Sip } from "../lib/sip";
import { Pairs } from "../schema/pairs";
import { Veiled } from "./veiled";
import type { changeValidator } from "../component/model";
import type { Installation, Referenced } from "./installation";
import type { Answered } from "../../../../docs/spec/sync/push.yaml";
import type { Forwarded } from "../../../../docs/spec/sync/keys.yaml";
import type { Inline } from "../../../../docs/spec/fields/lineage.yaml";

export type Change = Infer<ReturnType<typeof changeValidator>>;

/** {@link Answered} */
export class Digests {
  readonly #at = new Map<string, number>();
  readonly #places: number[] = [];
  readonly #prints = new Prints();
  readonly #sip: Sip;
  static readonly #NONE: readonly string[] = [];

  constructor(
    rows: ArrayBuffer | undefined,
    private readonly minted: ReadonlyMap<string, string>,
    seed: string,
    private readonly inserted: ReadonlyMap<string, number>,
  ) {
    this.#sip = new Sip(Domain.PRINT_KEY, seed);
    const bytes = new Uint8Array(rows ?? new ArrayBuffer(0));
    for (let at = 0; at * 8 < bytes.length; at += 1) this.#at.set(Digests.#key(bytes, at * 8), at);
  }

  static #key(this: void, bytes: Uint8Array, at: number): string {
    return String.fromCharCode(
      (bytes[at] ?? 0) | ((bytes[at + 1] ?? 0) << 8),
      (bytes[at + 2] ?? 0) | ((bytes[at + 3] ?? 0) << 8),
      (bytes[at + 4] ?? 0) | ((bytes[at + 5] ?? 0) << 8),
      (bytes[at + 6] ?? 0) | ((bytes[at + 7] ?? 0) << 8),
    );
  }

  /** {@link Answered} */
  digest(rowId: string, row: GenericDocument | null, omitted: readonly string[]): Uint8Array {
    const name = this.inserted.get(rowId) ?? this.minted.get(rowId) ?? rowId;
    return this.#prints.wrote(this.#sip, name, row, omitted, this.minted);
  }

  get places(): readonly number[] {
    return this.#places;
  }

  claim(places: Iterable<number>): void {
    const claimed = new Set(places);
    for (const [key, at] of this.#at) if (claimed.has(at)) this.#at.delete(key);
  }

  /** {@link Inline} */
  static #named(
    this: void,
    row: GenericDocument | null,
    { named: refs }: Referenced,
  ): GenericDocument | null {
    if (row === null || refs.length === 0) return row;
    const named = Value.clone(row);
    for (const { path, lineage } of refs) new Pointer(path).write(named, lineage);
    return named;
  }

  /** {@link Answered} */
  static #omitted(
    this: void,
    { mergeFields }: Installation,
    table: string,
    row: GenericDocument | null,
  ): readonly string[] {
    const merged = mergeFields.get(table);
    return merged === undefined
      ? Digests.#NONE
      : [...merged.keys()].filter((field) => Veiled.decode(row?.[field]) === undefined);
  }

  /** {@link Answered} */
  #keyed(
    rowId: string,
    row: GenericDocument | null,
    omitted: readonly string[],
    refs: Referenced,
  ): string {
    return Digests.#key(this.digest(rowId, Digests.#named(row, refs), omitted), 0);
  }

  /** {@link Forwarded} */
  holds(
    installation: Installation,
    table: string,
    rowId: string,
    row: GenericDocument | null,
    pairs: Pairs,
  ): boolean {
    const omitted = Digests.#omitted(installation, table, row);
    const refs = installation.refs(table, row, pairs);
    return this.#at.has(this.#keyed(rowId, row, omitted, refs));
  }

  /** {@link Answered} */
  change(
    installation: Installation,
    table: string,
    rowId: string,
    row: GenericDocument | null,
    inserted: boolean,
    pairs: Pairs = Pairs.NONE,
  ): Change | undefined {
    const omitted = Digests.#omitted(installation, table, row);
    const refs = installation.refs(table, row, pairs);
    const key = this.#keyed(rowId, row, omitted, refs);
    const at = this.#at.get(key);
    if (at === undefined) {
      if (row === null) return { table, rowId };
      const named = refs.packed.empty ? {} : { refs: refs.packed.bytes };
      if (!inserted) return { table, rowId, fields: row, ...named };
      const { _creationTime: _created, ...made } = row;
      return { table, rowId, fields: { ...made, _id: rowId }, ...named };
    }
    this.#at.delete(key);
    if (row === null) {
      this.#places.push(at);
      return undefined;
    }
    let fields: Record<string, unknown> | undefined;
    for (const field of omitted) {
      const value = row[field];
      if (value === undefined) continue;
      fields ??= {};
      Value.put(fields, field, value);
    }
    if (fields !== undefined) return { at, fields };
    this.#places.push(at);
    return undefined;
  }
}
