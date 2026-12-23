import { type Infer, type Value, v } from "convex/values";

import { DocumentSize } from "../../lib/size";
import { type Kind, emptyValue } from "../../sequence/schema";
import { equalValues } from "../../sequence/values";
import { Rows } from "../../lib/rows";
import type { Version } from "./version";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";
import type { Replay } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Hold} */
export const framedValidator = () =>
  v.object({
    row: v.object({ table: v.string(), id: v.string() }),
    base: v.number(),
    stored: v.number(),
    versions: v.number(),
    absent: v.optional(v.literal(true)),
    owed: v.optional(v.literal(true)),
  });
export type Framed = Infer<ReturnType<typeof framedValidator>>;

/** {@link Replay} {@link Hold} */
export class Patched {
  readonly #rows = new Rows<{ bytes: number; versions: number; written: boolean }>();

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
  ): { bytesWritten: number; documentsWritten: number } {
    const { table, id } = framed.row;
    const row = this.#rows.get(table, id) ?? {
      bytes: framed.base,
      versions: framed.versions,
      written: framed.owed === true,
    };
    this.#rows.set(table, id, row);
    const before = row.written ? row.bytes : undefined;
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
    if (version !== undefined) {
      row.bytes += row.versions + key + DocumentSize.value(version);
      row.versions = 0;
    }
    row.written ||= shown || restored;
    if (!row.written) return { bytesWritten: 0, documentsWritten: 0 };
    return {
      bytesWritten: row.bytes - (before ?? 0),
      documentsWritten: before === undefined ? 1 : 0,
    };
  }

  get largest(): number {
    let largest = 0;
    for (const [, , row] of this.#rows.entries())
      if (row.written) largest = Math.max(largest, row.bytes);
    return largest;
  }

  /** {@link Hold} */
  static bytes(this: void, name: string, value: Value): number {
    return Patched.#key(name) + DocumentSize.value(value);
  }

  static #key(this: void, name: string): number {
    const size = new DocumentSize();
    size.key(name);
    return size.bytes;
  }
}
