import { type Infer, type Value, v } from "convex/values";

import { DocumentSize } from "../../lib/size";
import { type Kind, emptyValue } from "../../sequence/schema";
import { equalValues } from "../../sequence/values";
import { Rows } from "../../server/rows";
import type { Version } from "./version";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";
import type { Replay } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Hold} */
export const framedValidator = () =>
  v.object({
    row: v.object({ table: v.string(), id: v.string() }),
    base: v.number(),
    stored: v.number(),
    absent: v.optional(v.literal(true)),
  });
export type Framed = Infer<ReturnType<typeof framedValidator>>;

/** {@link Replay} {@link Hold} */
export class Patched {
  readonly #rows = new Rows<{ bytes: number; written: boolean }>();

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
    const { table, id } = framed.row;
    const row = this.#rows.get(table, id) ?? { bytes: framed.base, written: false };
    this.#rows.set(table, id, row);
    const key = Patched.#key(name);
    const shown = folded.kind === "folded" && folded.shown === true;
    const taken =
      shown &&
      folded.value !== undefined &&
      (framed.absent !== true || !equalValues(folded.value, emptyValue(kind) ?? null));
    if (taken) row.bytes += key + DocumentSize.value(folded.value);
    else if (!shown && restored && value !== undefined)
      row.bytes += key + DocumentSize.value(value);
    else row.bytes += framed.stored;
    const version = shown ? folded.version : entry;
    if (version !== undefined) row.bytes += key + DocumentSize.value(version);
    row.written ||= shown || restored;
  }

  get bytes(): number {
    let bytes = 0;
    for (const [, , row] of this.#rows.entries()) if (row.written) bytes += row.bytes;
    return bytes;
  }

  get largest(): number {
    let largest = 0;
    for (const [, , row] of this.#rows.entries())
      if (row.written) largest = Math.max(largest, row.bytes);
    return largest;
  }

  get documents(): number {
    let documents = 0;
    for (const [, , row] of this.#rows.entries()) if (row.written) documents += 1;
    return documents;
  }

  static #key(this: void, name: string): number {
    const size = new DocumentSize();
    size.key(name);
    return size.bytes;
  }
}
