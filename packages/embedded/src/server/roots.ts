import type { GenericDataModel, GenericDatabaseReader } from "convex/server";

import { Keyrings } from "../component/keyring";
import { hostedError } from "../lib/error";
import { readEntry } from "../lib/sealed";
import { Embedded } from "../schema/embedded";
import type { Borne, Hosted } from "../../../../docs/spec/sync/keys.yaml";
import type { Inline } from "../../../../docs/spec/fields/lineage.yaml";

/** {@link Hosted}, {@link Borne} */
export class Roots {
  constructor(private readonly db: GenericDatabaseReader<GenericDataModel>) {}

  /** {@link Inline} */
  async lineage(table: string, id: string): Promise<string | undefined> {
    const normalized = this.db.normalizeId(table, id);
    const row = normalized === null ? null : await this.db.get(normalized);
    return row === null ? undefined : (Embedded.decode(row).lineage ?? id);
  }

  /** {@link Borne} */
  async ensure(entries: readonly ArrayBuffer[]): Promise<void> {
    const [first] = entries;
    if (first === undefined) return;
    const { op } = Keyrings.decoded(first, readEntry, "a root").body;
    if (op.op !== "root" || op.name.kind !== "row") return;
    const { table, row } = op.name;
    const lineage = (await this.lineage(table, row)) ?? row;
    if (lineage !== row)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `a root naming row ${lineage} of ${table} by its hosted id`,
      );
  }
}
