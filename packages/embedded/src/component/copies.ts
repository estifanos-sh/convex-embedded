import type { Value } from "convex/values";

import { record } from "../lib/record";
import { Rows } from "../lib/rows";
import type { HeldWrite } from "../server/ran";
import type { Entered, NamedWrite } from "./fieldwrite";

/** docs/spec/fields/merge.yaml, Mirrored */
export class Copies {
  readonly #stood = new Rows<Map<string, Value>>();

  constructor(private readonly unnamed: readonly HeldWrite[]) {
    for (const { table, rowId, field, written } of unnamed)
      if (written.kind === "value") this.#keep(table, rowId, field, written.value);
  }

  hosted(): HeldWrite[] {
    return this.unnamed.map((write) => {
      const text = this.#plain(write.table, write.rowId, write.of);
      return text === undefined ? write : { ...write, written: { kind: "value", value: text } };
    });
  }

  static ordered(this: void, writes: readonly NamedWrite[]): NamedWrite[] {
    return [...writes].sort((a, b) => Number(a.of !== undefined) - Number(b.of !== undefined));
  }

  named(write: NamedWrite): NamedWrite {
    const text = this.#plain(write.table, write.rowId, write.of);
    if (text === undefined) return write;
    const { argument: _argument, emptied: _emptied, restored: _restored, ...judged } = write;
    return { ...judged, written: { kind: "value", value: text } };
  }

  /** docs/spec/fields/merge.yaml, Mirrored */
  static entry(
    this: void,
    { table, rowId, kind }: NamedWrite | HeldWrite,
    name: string,
    value: Value | undefined,
    version: Entered["version"],
  ): Entered {
    return { table, rowId, name, kind, value, ...(version === undefined ? {} : { version }) };
  }

  stood({ table, rowId, name }: NamedWrite, value: Value | undefined): void {
    if (value !== undefined) this.#keep(table, rowId, name, value);
  }

  #keep(table: string, rowId: string, field: string, value: Value): void {
    const row = this.#stood.get(table, rowId) ?? new Map<string, Value>();
    this.#stood.set(table, rowId, row.set(field, value));
  }

  #plain(table: string, rowId: string, source: string | undefined): string | undefined {
    if (source === undefined) return undefined;
    const text = record(this.#stood.get(table, rowId)?.get(source))?.text;
    return typeof text === "string" ? text : undefined;
  }
}
