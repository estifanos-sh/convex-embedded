import type { GenericDataModel, GenericDatabaseReader } from "convex/server";

import { Keyrings } from "../component/keyring";
import { Minted } from "../lib/minted";
import { readEntry } from "../lib/sealed";
import { Embedded } from "../schema/embedded";
import type { Borne, Hosted } from "../../../../docs/spec/sync/keys.yaml";
import type { Inline } from "../../../../docs/spec/fields/lineage.yaml";
import type { Looked } from "../../../../docs/spec/fields/sealed.yaml";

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
  async carried<Root extends { entries: readonly ArrayBuffer[] }>(
    principal: string,
    roots: readonly Root[],
  ): Promise<Array<{ principal: string } & Root>> {
    return await Promise.all(roots.map(async (root) => await this.marked({ principal, ...root })));
  }

  /** {@link Borne}, {@link Looked} */
  async marked<Call extends { entries: readonly ArrayBuffer[] }>(
    call: Call,
  ): Promise<Call | (Call & { unlineaged: true })> {
    const [first] = call.entries;
    if (first === undefined) return call;
    const { op } = Keyrings.decoded(first, readEntry, "a root").body;
    if (op.op !== "root" || op.name.kind !== "row") return call;
    const { table, row } = op.name;
    if (Minted.owner(row) === table || (await this.lineage(table, row)) === row) return call;
    return { ...call, unlineaged: true };
  }
}
