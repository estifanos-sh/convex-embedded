import type { GenericDocument } from "convex/server";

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
  readonly #entries = new Map<string, Entry>();

  get(key: string): Entry | undefined {
    return this.#entries.get(key);
  }

  has(key: string): boolean {
    return this.#entries.has(key);
  }

  value(key: string): GenericDocument | null | undefined {
    const entry = this.#entries.get(key);
    if (entry === undefined) return undefined;
    return entry.kind === "gone" ? null : entry.row;
  }

  /** {@link Snapshot} */
  stood(key: string, row: GenericDocument | null): void {
    this.#entries.set(key, { kind: "stood", row });
  }

  read(key: string, row: GenericDocument | null): void {
    this.#entries.set(key, row === null ? { kind: "gone" } : { kind: "read", row });
  }

  /** {@link Inserted} */
  inserted(key: string, row: GenericDocument): void {
    this.#entries.set(key, { kind: "inserted", row });
  }

  /** {@link Inserted} */
  wrote(key: string, row: GenericDocument | null | undefined): void {
    if (row === undefined) {
      this.#entries.delete(key);
      return;
    }
    const entry = this.#entries.get(key);
    if (row === null) this.#entries.set(key, { kind: "gone" });
    else if (entry?.kind === "inserted" || entry?.kind === "asked")
      this.#entries.set(key, { ...entry, row });
    else this.#entries.set(key, { kind: "read", row });
  }

  /** {@link Inserted} */
  ask(
    key: string,
    asking: () => Promise<GenericDocument | null>,
  ): Promise<GenericDocument | null> | undefined {
    const entry = this.#entries.get(key);
    if (entry?.kind === "asked") return entry.read;
    if (entry?.kind !== "inserted") return undefined;
    const read = asking();
    this.#entries.set(key, { kind: "asked", row: entry.row, read });
    return read;
  }

  /** {@link Inserted} */
  answered(
    key: string,
    read: Promise<GenericDocument | null>,
    stored: GenericDocument | null | undefined,
  ): void {
    const entry = this.#entries.get(key);
    if (entry?.kind !== "asked" || entry.read !== read) return;
    if (stored === undefined) this.#entries.set(key, { kind: "inserted", row: entry.row });
    else if (stored === null) this.#entries.set(key, { kind: "gone" });
    else
      this.#entries.set(key, {
        kind: "read",
        row: { ...entry.row, _creationTime: stored._creationTime },
      });
  }

  /** {@link Inserted} */
  stamped(key: string, stored: GenericDocument): void {
    const entry = this.#entries.get(key);
    if (entry?.kind === "inserted" || entry?.kind === "asked")
      this.#entries.set(key, {
        kind: "read",
        row: { ...entry.row, _creationTime: stored._creationTime },
      });
  }

  delete(key: string): void {
    this.#entries.delete(key);
  }

  clear(): void {
    this.#entries.clear();
  }
}
