import type { GenericDocument } from "convex/server";

import { Rows } from "../lib/rows";

import type { Inserted, Snapshot } from "../../../../docs/spec/fields/log.yaml";

/** {@link Snapshot}, {@link Inserted} */
export type Entry =
  | { readonly kind: "stood"; readonly row: GenericDocument | null }
  | { readonly kind: "read"; readonly row: GenericDocument }
  | { readonly kind: "inserted"; readonly row: GenericDocument }
  | {
      readonly kind: "asked";
      readonly row: GenericDocument;
      readonly read: Promise<GenericDocument | null>;
    }
  | { readonly kind: "gone" };

/** {@link Snapshot}, {@link Inserted} */
export class Cached {
  readonly #entries = new Rows<Entry>();

  get(table: string, rowId: string): Entry | undefined {
    return this.#entries.get(table, rowId);
  }

  has(table: string, rowId: string): boolean {
    return this.#entries.has(table, rowId);
  }

  value(table: string, rowId: string): GenericDocument | null | undefined {
    const entry = this.#entries.get(table, rowId);
    if (entry === undefined) return undefined;
    return entry.kind === "gone" ? null : entry.row;
  }

  /** {@link Snapshot} */
  stood(table: string, rowId: string, row: GenericDocument | null): void {
    this.#entries.set(table, rowId, { kind: "stood", row });
  }

  read(table: string, rowId: string, row: GenericDocument | null): void {
    this.#entries.set(table, rowId, row === null ? { kind: "gone" } : { kind: "read", row });
  }

  /** {@link Inserted} */
  inserted(table: string, rowId: string, row: GenericDocument): void {
    this.#entries.set(table, rowId, { kind: "inserted", row });
  }

  /** {@link Inserted} */
  wrote(table: string, rowId: string, row: GenericDocument | null | undefined): void {
    if (row === undefined) {
      this.#entries.delete(table, rowId);
      return;
    }
    const entry = this.#entries.get(table, rowId);
    if (row === null) this.#entries.set(table, rowId, { kind: "gone" });
    else if (entry?.kind === "inserted" || entry?.kind === "asked")
      this.#entries.set(table, rowId, { ...entry, row });
    else this.#entries.set(table, rowId, { kind: "read", row });
  }

  /** {@link Inserted} */
  ask(
    table: string,
    rowId: string,
    asking: () => Promise<GenericDocument | null>,
  ): Promise<GenericDocument | null> | undefined {
    const entry = this.#entries.get(table, rowId);
    if (entry?.kind === "asked") return entry.read;
    if (entry?.kind !== "inserted") return undefined;
    const read = asking();
    this.#entries.set(table, rowId, { kind: "asked", row: entry.row, read });
    return read;
  }

  /** {@link Inserted} */
  answered(
    table: string,
    rowId: string,
    read: Promise<GenericDocument | null>,
    stored: GenericDocument | null | undefined,
  ): void {
    const entry = this.#entries.get(table, rowId);
    if (entry?.kind !== "asked" || entry.read !== read) return;
    if (stored === undefined) this.#entries.set(table, rowId, { kind: "inserted", row: entry.row });
    else if (stored === null) this.#entries.set(table, rowId, { kind: "gone" });
    else
      this.#entries.set(table, rowId, {
        kind: "read",
        row: { ...entry.row, _creationTime: stored._creationTime },
      });
  }

  /** {@link Inserted} */
  stamped(table: string, rowId: string, stored: GenericDocument): void {
    const entry = this.#entries.get(table, rowId);
    if (entry?.kind === "inserted" || entry?.kind === "asked")
      this.#entries.set(table, rowId, {
        kind: "read",
        row: { ...entry.row, _creationTime: stored._creationTime },
      });
  }

  delete(table: string, rowId: string): void {
    this.#entries.delete(table, rowId);
  }

  clear(): void {
    this.#entries.clear();
  }
}
