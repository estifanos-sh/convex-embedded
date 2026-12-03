import type { Value } from "convex/values";

import { DocumentSize } from "../../lib/size";
import { type Kind, Schema } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import type { Version } from "./version";
import type { Holding } from "../../../../../docs/spec/fields/log.yaml";
import type { Replay } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

/** How a held field's row stands before the push patches it: the row it shares with the hold's
 * other fields of it, the row's size with every such field's value and version entry left out,
 * the bytes the field's key and value take in the row as it stands, none where it holds no value,
 * and whether the row holds no value of the field. */
export interface Framed {
  readonly row: string;
  readonly base: number;
  readonly stored: number;
  readonly absent?: true;
}

/**
 * {@link Replay}, {@link Holding}: the push's one patch of each row a hold reaches, measured as
 * Convex counts a patch's write, at the row's new size (convex-backend `database/src/writes.rs`
 * `Writes::update`): a field the hold shows takes its folded value where the fold answered one
 * and its version entry, one it does not show restored from a seat takes the seat's base, and
 * every other keeps what the row holds as it stands, not the value the hold was handed. A row
 * whose fields the hold neither shows nor restores is not written.
 */
export class Patched {
  readonly #rows = new Map<string, { bytes: number; written: boolean }>();

  add(
    {
      name,
      kind,
      value,
      entry,
      restored,
      framed,
    }: {
      name: string;
      kind: Kind;
      value: Value | undefined;
      entry: Version | undefined;
      restored: boolean;
      framed: Framed;
    },
    folded: { kind: string; shown?: boolean; value?: Value; version?: Version },
  ): void {
    const row = this.#rows.get(framed.row) ?? { bytes: framed.base, written: false };
    this.#rows.set(framed.row, row);
    const key = Patched.#key(name);
    const shown = folded.kind === "folded" && folded.shown === true;
    const taken =
      shown &&
      folded.value !== undefined &&
      (framed.absent !== true || !Values.equal(folded.value, Schema.empty(kind) ?? null));
    if (taken) row.bytes += key + DocumentSize.value(folded.value);
    else if (!shown && restored && value !== undefined)
      row.bytes += key + DocumentSize.value(value);
    else row.bytes += framed.stored;
    const version = shown ? folded.version : entry;
    if (version !== undefined) row.bytes += key + DocumentSize.value(version);
    row.written ||= shown || restored;
  }

  /** The bytes the push's patches write. */
  get bytes(): number {
    let bytes = 0;
    for (const row of this.#rows.values()) if (row.written) bytes += row.bytes;
    return bytes;
  }

  /** The largest row the push's patches leave. */
  get largest(): number {
    let largest = 0;
    for (const row of this.#rows.values()) if (row.written) largest = Math.max(largest, row.bytes);
    return largest;
  }

  /** The documents the push's patches write: one a row. */
  get documents(): number {
    let documents = 0;
    for (const row of this.#rows.values()) if (row.written) documents += 1;
    return documents;
  }

  static #key(this: void, name: string): number {
    const size = new DocumentSize();
    size.key(name);
    return size.bytes;
  }
}
