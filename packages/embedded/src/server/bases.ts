import type { GenericDocument } from "convex/server";

import { Rows } from "../lib/rows";
import type { Snapped } from "./snapped";
import type { Snapshot } from "../../../../docs/spec/fields/log.yaml";

/** {@link Snapshot}: a replay's reads of the rows as its push's call found them. */
export class Bases {
  readonly #written = new Rows<true>();

  constructor(private readonly snapped: Snapped) {}

  /** {@link Snapshot} */
  forget(rows: readonly { table: string; rowId: string }[]): void {
    for (const { table, rowId } of rows) this.#written.set(table, rowId, true);
  }

  /** {@link Snapshot} */
  async read(table: string, rowId: string): Promise<GenericDocument | null | undefined> {
    return this.#written.has(table, rowId) ? undefined : await this.snapped.row(table, rowId);
  }

  /** {@link Snapshot} */
  async stand(): Promise<void> {
    await this.snapped.stand();
  }

  /** {@link Snapshot} */
  async keep(table: string, rowId: string): Promise<void> {
    await this.snapped.keep(table, rowId);
  }

  /** {@link Snapshot} */
  learn(table: string, rowId: string, row: GenericDocument | null): void {
    if (!this.#written.has(table, rowId)) this.snapped.learn(table, rowId, row);
  }
}
